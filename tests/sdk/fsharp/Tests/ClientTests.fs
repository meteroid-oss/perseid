/// The client of the petstore SDK: defaults, credentials, per-call options, logging and models.
module ClientTests

open System
open System.Net
open System.Net.Http
open System.Text
open System.Threading.Tasks
open Xunit
open Petstore
open Petstore.Models

let private petJson =
    """{"id":"1","name":"Rex","created_at":"2024-01-01T00:00:00Z"}"""

/// Answers every request with a pet, keeping the requests.
type private Origin() =
    inherit HttpMessageHandler()

    member val Seen = ResizeArray<HttpRequestMessage>()

    override this.SendAsync(request, _) =
        this.Seen.Add request

        Task.FromResult(
            new HttpResponseMessage(HttpStatusCode.OK, Content = new StringContent(petJson, Encoding.UTF8, "application/json"))
        )

let private ok (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got %A{error}"

let private header (request: HttpRequestMessage) (name: string) =
    match request.Headers.TryGetValues name with
    | true, values -> Some(String.Join(",", values))
    | _ -> None

let private client (origin: Origin) options =
    new PetstoreClient({ options with Token = Some "tok"; HttpClient = Some(new HttpClient(origin)) })

[<Fact>]
let ``The timeout defaults to the configured one`` () =
    Assert.Equal(TimeSpan.FromSeconds 60.0, PetstoreClientOptions.Default.Timeout)
    Assert.Equal(2, PetstoreClientOptions.Default.MaxRetries)

[<Fact>]
let ``The server of the spec is the default base URL`` () =
    task {
        let origin = new Origin()
        use client = client origin PetstoreClientOptions.Default
        let! pet = client.Pets.Retrieve "1"
        Assert.Equal("Rex", (ok pet).Name)
        Assert.Equal("https://petstore.example.com/pets/1", origin.Seen[0].RequestUri.ToString())
        Assert.Equal(Some "Bearer tok", header origin.Seen[0] "Authorization")
    }

[<Fact>]
let ``The base URL of the options wins and keeps its path`` () =
    task {
        let origin = new Origin()

        use client =
            client origin { PetstoreClientOptions.Default with BaseUrl = Some "https://proxy.test/v2/" }

        let! _ = client.Pets.Retrieve "a b"
        Assert.Equal("https://proxy.test/v2/pets/a%20b", origin.Seen[0].RequestUri.AbsoluteUri)
    }

[<Fact>]
let ``Client and call headers are sent, the call's winning`` () =
    task {
        let origin = new Origin()

        use client =
            client origin { PetstoreClientOptions.Default with Headers = [ "X-Team", "a"; "X-Trace", "client" ] }

        let! _ =
            client.Pets.Retrieve(
                "1",
                requestOptions = { RequestOptions.Default with Headers = [ "x-trace", "call" ] }
            )

        let sent = origin.Seen[0]
        Assert.Equal(Some "a", header sent "X-Team")
        Assert.Equal(Some "call", header sent "X-Trace")
        Assert.StartsWith("petstore-fsharp/", (header sent "User-Agent").Value)
    }

[<Fact>]
let ``Log receives each attempt`` () =
    task {
        let origin = new Origin()
        let attempts = ResizeArray<ApiAttempt>()

        use client =
            client origin { PetstoreClientOptions.Default with Log = Some attempts.Add }

        let! _ = client.Pets.Retrieve "7"
        let attempt = Assert.Single attempts
        Assert.Equal("pets.retrieve", attempt.Operation)
        Assert.Equal("GET", attempt.Method)
        Assert.Equal("https://petstore.example.com/pets/7", attempt.Url)
        Assert.Equal(0, attempt.Attempt)
        Assert.Equal(Some 200, attempt.StatusCode)
        Assert.Equal(None, attempt.Error)
        Assert.Equal(None, attempt.RetryIn)
    }

[<Fact>]
let ``Models are immutable records with value equality`` () =
    let pet = Pet.Create(DateTimeOffset.UnixEpoch, "1", "Rex")
    Assert.Equal(pet, { pet with Name = "Rex" })
    Assert.NotEqual(pet, { pet with Name = "Max" })
    Assert.Equal(PetList.Create [ pet ], PetList.Create [ { pet with Tag = None } ])
    Assert.Equal(pet, Json.deserialize<Pet> (Json.serialize pet))
