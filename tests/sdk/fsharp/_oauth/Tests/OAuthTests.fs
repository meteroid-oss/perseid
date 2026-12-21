/// The OAuth2 client credentials flow of the SDK generated from tests/fixtures/oauth.yaml, against a
/// handler that plays the token endpoint and the API.
module OAuthTests

open System
open System.Collections.Generic
open System.Net
open System.Net.Http
open System.Text
open System.Threading
open System.Threading.Tasks
open Xunit
open Vault

let baseUrl = "https://vault.test/v1"
let tokenUrl = "https://vault.test/v1/oauth/token"

let reply (status: HttpStatusCode) (body: string) =
    new HttpResponseMessage(status, Content = new StringContent(body, Encoding.UTF8, "application/json"))

/// Issues the access tokens `at-1`, `at-2`... and rejects those in `Revoked` with a 401.
type Server() =
    inherit HttpMessageHandler()

    let mutable issued = 0

    member val Seen = List<HttpRequestMessage * string>()
    member val Revoked = HashSet<string>()
    member val Scripted = Queue<HttpResponseMessage>()
    member val ExpiresIn = "3600" with get, set
    member val TokenDelay = TimeSpan.Zero with get, set

    member this.Tokens =
        lock this.Seen (fun () ->
            this.Seen
            |> Seq.filter (fun (request, _) -> string request.RequestUri = tokenUrl)
            |> List.ofSeq)

    /// The requests to the API, not to the token endpoint.
    member this.Calls =
        lock this.Seen (fun () ->
            this.Seen
            |> Seq.filter (fun (request, _) -> string request.RequestUri <> tokenUrl)
            |> List.ofSeq)

    override this.SendAsync(request, cancellationToken) =
        task {
            let! body =
                if isNull request.Content then
                    Task.FromResult ""
                else
                    request.Content.ReadAsStringAsync()

            lock this.Seen (fun () -> this.Seen.Add((request, body)))

            if string request.RequestUri = tokenUrl then
                do! Task.Delay(this.TokenDelay, cancellationToken)

                let scripted =
                    lock this.Scripted (fun () ->
                        if this.Scripted.Count > 0 then Some(this.Scripted.Dequeue()) else None)

                match scripted with
                | Some response -> return response
                | None ->
                    let n = Interlocked.Increment(&issued)

                    return
                        reply
                            HttpStatusCode.OK
                            $"""{{"access_token":"at-{n}","token_type":"Bearer","expires_in":{this.ExpiresIn}}}"""
            else
                let token =
                    match request.Headers.Authorization with
                    | null -> "anonymous"
                    | header -> header.Parameter

                if this.Revoked.Contains token then
                    return reply HttpStatusCode.Unauthorized """{"message":"revoked"}"""
                else
                    return reply HttpStatusCode.OK $"""{{"status":"{token}"}}"""
        }

let options (server: Server) =
    { VaultClientOptions.Default with
        BaseUrl = Some baseUrl
        ClientId = Some "id"
        ClientSecret = Some "secret"
        MaxRetries = 0
        HttpClient = Some(new HttpClient(server)) }

let basic (id: string) (secret: string) =
    Convert.ToBase64String(Encoding.UTF8.GetBytes $"{id}:{secret}")

let status (result: Result<Models.Health, ApiError>) =
    match result with
    | Ok health -> health.Status
    | Error error -> failwith $"expected a value, got %A{error}"

[<Fact>]
let ``A token is fetched on first use and kept`` () =
    task {
        let server = new Server()
        use client = new VaultClient(options server)
        let! first = client.Account.RetrieveMachine()
        Assert.Equal("at-1", status first)
        let! second = client.Account.RetrieveMachine()
        Assert.Equal("at-1", status second)
        let request, body = Assert.Single(server.Tokens)
        Assert.Equal(HttpMethod.Post, request.Method)
        Assert.Equal("application/x-www-form-urlencoded", request.Content.Headers.ContentType.MediaType)
        Assert.Equal("Basic", request.Headers.Authorization.Scheme)
        Assert.Equal(basic "id" "secret", request.Headers.Authorization.Parameter)
        Assert.Equal("grant_type=client_credentials&scope=secrets.read+secrets.write", body)
        Assert.Equal("Bearer at-1", (fst server.Seen[1]).Headers.Authorization.ToString())
    }

[<Fact>]
let ``Public operations send no credentials and fetch no token`` () =
    task {
        let server = new Server()
        use client = new VaultClient(options server)
        let! health = client.Account.CheckHealth()
        Assert.Equal("anonymous", status health)
        Assert.Empty(server.Tokens)
        Assert.Null((fst server.Seen[0]).Headers.Authorization)
        let! session = client.Account.CreateSession()
        Assert.Equal("at-1", status session)
    }

[<Fact>]
let ``Credentials are form-encoded before the basic header, or sent in the body`` () =
    task {
        let odd = new Server()

        do!
            task {
                use client =
                    new VaultClient(
                        { options odd with
                            ClientId = Some "a b"
                            ClientSecret = Some "p@ss:word" }
                    )

                let! _ = client.Account.RetrieveMachine()
                ()
            }

        Assert.Equal(basic "a+b" "p%40ss%3Aword", (fst odd.Tokens[0]).Headers.Authorization.Parameter)

        let inBody = new Server()

        do!
            task {
                use client = new VaultClient({ options inBody with OAuthClientAuthInBody = true })
                let! _ = client.Account.RetrieveMachine()
                ()
            }

        let request, body = inBody.Tokens[0]
        Assert.Null(request.Headers.Authorization)
        Assert.Contains("client_id=id&client_secret=secret", body)
    }

[<Fact>]
let ``An expired token is renewed`` () =
    task {
        let server = new Server(ExpiresIn = "0")
        use client = new VaultClient(options server)
        let! first = client.Account.RetrieveMachine()
        Assert.Equal("at-1", status first)
        let! second = client.Account.RetrieveMachine()
        Assert.Equal("at-2", status second)
        Assert.Equal(2, server.Tokens.Length)
    }

[<Fact>]
let ``A token the API rejects is replaced once`` () =
    task {
        let server = new Server()
        server.Revoked.Add "at-1" |> ignore
        let attempts = List<ApiAttempt>()

        do!
            task {
                use client = new VaultClient({ options server with Log = Some attempts.Add })
                let! renewed = client.Account.RetrieveMachine()
                Assert.Equal("at-2", status renewed)
                Assert.Equal(2, server.Tokens.Length)
                let rejected = Assert.Single(attempts, fun attempt -> attempt.StatusCode = Some 401)
                Assert.Equal(None, rejected.RetryIn)
                Assert.Equal(2, server.Calls.Length)
                let! kept = client.Account.RetrieveMachine()
                Assert.Equal("at-2", status kept)
                Assert.Equal(2, server.Tokens.Length)
            }

        let always = new Server()

        for token in [ "at-1"; "at-2"; "at-3" ] do
            always.Revoked.Add token |> ignore

        do!
            task {
                use client = new VaultClient(options always)
                let! result = client.Account.RetrieveMachine()

                match result with
                | Error(Unauthorized _) -> ()
                | other -> failwith $"expected Unauthorized, got %A{other}"
            }

        Assert.Equal(2, always.Tokens.Length)
    }

[<Fact>]
let ``The token request is retried like any request`` () =
    task {
        // F# has no retry schedule: one retry waits the first backoff, at most half a second.
        let busy = new Server()
        busy.Scripted.Enqueue(reply HttpStatusCode.ServiceUnavailable "{}")

        do!
            task {
                use client = new VaultClient({ options busy with MaxRetries = 1 })
                let! result = client.Account.RetrieveMachine()
                Assert.Equal("at-1", status result)
            }

        Assert.Equal(2, busy.Tokens.Length)

        let invalid = new Server()
        invalid.Scripted.Enqueue(reply HttpStatusCode.Unauthorized """{"error":"invalid_client"}""")

        do!
            task {
                use client = new VaultClient(options invalid)
                let! result = client.Account.RetrieveMachine()

                match result with
                | Error(Unauthorized e) -> Assert.Contains("invalid_client", e.Body)
                | other -> failwith $"expected Unauthorized, got %A{other}"
            }

        Assert.Single(invalid.Seen) |> ignore

        let empty = new Server()
        empty.Scripted.Enqueue(reply HttpStatusCode.OK """{"token_type":"Bearer"}""")

        do!
            task {
                use client = new VaultClient(options empty)
                let! result = client.Account.RetrieveMachine()

                match result with
                | Error(Decode _) -> ()
                | other -> failwith $"expected Decode, got %A{other}"
            }
    }

[<Fact>]
let ``Concurrent calls share one token request`` () =
    task {
        let server = new Server(TokenDelay = TimeSpan.FromMilliseconds 100.0)
        use client = new VaultClient(options server)
        let! results = Task.WhenAll(Array.init 4 (fun _ -> client.Account.RetrieveMachine()))

        for result in results do
            Assert.Equal("at-1", status result)

        Assert.Single(server.Tokens) |> ignore
    }

[<Fact>]
let ``A token wins over the client credentials`` () =
    task {
        let server = new Server()
        use client = new VaultClient({ options server with Token = Some "static" })
        let! result = client.Account.RetrieveMachine()
        Assert.Equal("static", status result)
        Assert.Empty(server.Tokens)
    }

[<Fact>]
let ``The credentials default to the environment`` () =
    task {
        let saved =
            [ "VAULT_CLIENT_ID"; "VAULT_CLIENT_SECRET" ]
            |> List.map (fun name -> name, Environment.GetEnvironmentVariable name)

        Environment.SetEnvironmentVariable("VAULT_CLIENT_ID", "env-id")
        Environment.SetEnvironmentVariable("VAULT_CLIENT_SECRET", "env-secret")

        try
            let server = new Server()

            use client =
                new VaultClient(
                    { options server with
                        ClientId = None
                        ClientSecret = None }
                )

            let! result = client.Account.RetrieveMachine()
            Assert.Equal("at-1", status result)
            Assert.Equal(basic "env-id" "env-secret", (fst server.Tokens[0]).Headers.Authorization.Parameter)
        finally
            for name, value in saved do
                Environment.SetEnvironmentVariable(name, value)
    }
