/// Requests, retries, logging, streams and errors, against an in-process handler.
module HttpTests

open System
open System.Diagnostics
open System.Net
open System.Net.Http
open System.Text
open System.Text.Json
open System.Threading
open System.Threading.Tasks
open FSharp.Control
open Xunit
open Torture
open Torture.Models
open HttpSupport

[<Fact>]
let ``Without a server the base URL is required`` () =
    task {
        let error =
            Assert.Throws<ArgumentException>(
                Action(fun () -> new TortureClient({ TortureClientOptions.Default with Token = Some "token" }) |> ignore)
            )

        Assert.Contains("BaseUrl", error.Message)
        Assert.Contains("TORTURE_BASE_URL", error.Message)
        Environment.SetEnvironmentVariable("TORTURE_BASE_URL", "https://env.test/v2")

        try
            let server = new Server(fun _ _ _ -> Task.FromResult(reply 200 thingJson))
            use client = connect server { TortureClientOptions.Default with Token = Some "token" }
            let! thing = client.Things.Retrieve "t1"
            ok thing |> ignore
            Assert.Equal("https://env.test/v2/things/t1", (fst server.Seen.Head).RequestUri.ToString())
        finally
            Environment.SetEnvironmentVariable("TORTURE_BASE_URL", null)
    }

[<Fact>]
let ``Keeps the base path and escapes path parameters`` () =
    task {
        let client, server = client (fun _ -> reply 200 thingJson)
        use _ = client

        let! thing =
            client.Things.Update("a/b", { ThingPatch.Create() with Count = Skippable.Include(Some 9007199254740993L) })

        let request, body = server.Seen.Head
        Assert.Equal("/v1/things/a%2Fb", request.RequestUri.AbsolutePath)
        Assert.Equal("""{"count":9007199254740993}""", body)
        Assert.Equal("t1", (ok thing).Id)
    }

[<Fact>]
let ``Sends query parameters`` () =
    task {
        let client, server = client (fun _ -> reply 200 """{"data":[]}""")
        use _ = client

        let! list =
            client.Things.List(
                "r",
                ids = [ "a"; "b" ],
                csvIds = [ "c"; "d" ],
                kind = Kind.Beta2,
                since = DateTimeOffset(2024, 1, 2, 3, 4, 5, TimeSpan.FromHours 1.0),
                big = 9007199254740993L,
                flag = true,
                ratio = 0.5
            )

        ok list |> ignore
        let request = fst server.Seen.Head

        Assert.Equal(
            "?ids=a&ids=b&csv_ids=c%2Cd&kind=beta-2&since=2024-01-02T03%3A04%3A05%2B01%3A00&big=9007199254740993&flag=true&ratio=0.5",
            request.RequestUri.Query
        )

        Assert.Equal(Some "r", header request "X-Required")
    }

[<Fact>]
let ``Sends one idempotency key, the caller's first`` () =
    task {
        let client, server = client (fun _ -> reply 201 thingJson)
        use _ = client
        let body = ThingCreate.Create(Kind.Alpha, "n")
        let! _ = client.Things.Create(body, "mine")

        let! _ =
            client.Things.Create(
                body,
                requestOptions = { RequestOptions.Default with Headers = [ "IDEMPOTENCY-KEY", "theirs" ] }
            )

        let! _ = client.Things.Create(body, requestOptions = { RequestOptions.Default with IdempotencyKey = Some "option" })
        let! _ = client.Things.Create body
        let keys = server.Seen |> List.map (fun (request, _) -> header request "Idempotency-Key")
        Assert.Equal<string option list>([ Some "mine"; Some "theirs"; Some "option" ], List.take 3 keys)
        Assert.Matches("^auto_[0-9a-f-]{36}$", keys[3].Value)
    }

[<Fact>]
let ``Sends the fixed headers unless the call sets them`` () =
    task {
        let client, server = client (fun _ -> reply 200 thingJson)
        use _ = client
        let! _ = client.Things.Retrieve "t1"

        let! _ =
            client.Things.Retrieve(
                "t1",
                requestOptions = { RequestOptions.Default with Headers = [ "TORTURE-VERSION", "2.0.0" ] }
            )

        let versions = server.Seen |> List.map (fun (request, _) -> header request "Torture-Version")
        Assert.Equal<string option list>([ Some "1.0.0"; Some "2.0.0" ], versions)
    }

[<Fact>]
let ``Takes per-call headers`` () =
    task {
        let client, server = client (fun _ -> reply 200 thingJson)
        use _ = client

        let! _ =
            client.Things.Retrieve(
                "t1",
                requestOptions =
                    { RequestOptions.Default with
                        Headers = [ "X-Extra", "1"; "User-Agent", "mine" ] }
            )

        let request = fst server.Seen.Head
        Assert.Equal(Some "1", header request "X-Extra")
        Assert.Equal(Some "mine", header request "User-Agent")
        Assert.Equal(Some "Bearer token", header request "Authorization")
    }

[<Theory>]
[<InlineData(429, 3)>]
[<InlineData(408, 3)>]
[<InlineData(502, 3)>]
[<InlineData(501, 3)>]
[<InlineData(409, 1)>]
[<InlineData(400, 1)>]
let ``Retries transient failures`` (status: int, attempts: int) =
    task {
        let client, server = client (fun _ -> reply status "{}")
        use _ = client
        let! result = client.Things.Retrieve "t1"
        Assert.Equal(Some status, (failed result).StatusCode)
        Assert.Equal(attempts, server.Count)

        if attempts > 1 then
            Assert.Equal(Some "2", header (fst (List.last server.Seen)) "torture-retry-count")
    }

[<Fact>]
let ``Does not retry a PATCH without an idempotency key`` () =
    task {
        let client, server = client (fun _ -> reply 500 "{}")
        use _ = client
        let! once = client.Things.Update("t1", ThingPatch.Create())
        Assert.Equal(Some 500, (failed once).StatusCode)
        Assert.Equal(1, server.Count)

        let! keyed =
            client.Things.Update(
                "t1",
                ThingPatch.Create(),
                requestOptions = { RequestOptions.Default with IdempotencyKey = Some "k" }
            )

        Assert.Equal(Some 500, (failed keyed).StatusCode)
        Assert.Equal(4, server.Count)
    }

[<Fact>]
let ``Retries a rate-limited PATCH without an idempotency key`` () =
    task {
        let client, server = client (fun _ -> reply 429 "{}")
        use _ = client
        let! result = client.Things.Update("t1", ThingPatch.Create())

        match failed result with
        | RateLimited _ -> ()
        | other -> failwith $"expected RateLimited, got {other}"

        Assert.Equal(3, server.Count)
        Assert.Equal(Some "2", header (fst (List.last server.Seen)) "torture-retry-count")
    }

/// A server whose connection always fails.
let private refusing () =
    new Server(fun _ _ _ -> raise (HttpRequestException "refused"))

[<Fact>]
let ``Does not retry a PATCH that failed to connect`` () =
    task {
        let server = refusing ()
        use client = connect server { options with MaxRetries = 1 }
        let! result = client.Things.Update("t1", ThingPatch.Create())

        match failed result with
        | Network _ -> ()
        | other -> failwith $"expected Network, got {other}"

        Assert.Equal(1, server.Count)
    }

[<Fact>]
let ``Backs off instead of a far Retry-After`` () =
    task {
        let client, server =
            client (fun n ->
                let response = if n > 2 then reply 200 thingJson else reply 503 "{}"
                response.Headers.TryAddWithoutValidation("Retry-After", (if n = 1 then "3600" else "-5")) |> ignore
                response)

        use _ = client
        let clock = Stopwatch.StartNew()
        let! thing = client.Things.Retrieve "t1"
        ok thing |> ignore
        Assert.Equal(3, server.Count)
        Assert.InRange(clock.Elapsed, TimeSpan.Zero, TimeSpan.FromSeconds 30.0)
    }

/// An event stream answering a request, with a request id.
let private events (text: string) =
    let response =
        new HttpResponseMessage(
            HttpStatusCode.OK,
            Content = new StringContent(text, Encoding.UTF8, "text/event-stream")
        )

    response.Headers.Add("x-request-id", "req_1")
    response

[<Fact>]
let ``Stream twins set stream without touching the body`` () =
    task {
        let client, server = client (fun _ -> events "data: {\"text\":\"hi\"}\n\ndata: [DONE]\n\n")
        use _ = client
        let! first = client.Chats.CreateStream()
        use stream = ok first
        let! items = TaskSeq.toListAsync stream
        let body = { ChatRequest.Create() with Model = Some "m" }
        let! second = client.Chats.CreateStream body
        (ok second :> IDisposable).Dispose()
        Assert.Equal<string list>([ "hi" ], items |> List.map (fun item -> (ok item).Text))
        let bodies = server.Seen |> List.map snd
        Assert.Equal<string list>([ """{"stream":true}"""; """{"model":"m","stream":true}""" ], bodies)
        Assert.Equal(None, body.Stream)
    }

/// The items of the chat stream.
let private items (client: TortureClient) =
    task {
        let! result = client.Chats.CreateStream()
        use stream = ok result
        return! TaskSeq.toListAsync stream
    }

[<Theory>]
[<InlineData("event: error\ndata: {\"error\":{\"type\":\"server_error\",\"message\":\"overloaded\"}}\n\n")>]
[<InlineData("data: {\"error\":{\"type\":\"server_error\",\"message\":\"overloaded\"}}\n\n")>]
let ``An error in a stream is an error item that ends it`` (error: string) =
    task {
        let client, _ =
            client (fun _ ->
                events ("event: ping\ndata: alive\n\ndata: {\"text\":\"hi\"}\n\n" + error + "data: {\"text\":\"late\"}\n\n"))

        use _ = client
        let! received = items client
        Assert.Equal(2, received.Length)
        Assert.Equal("hi", (ok received[0]).Text)
        let failure = failed received[1]
        Assert.Equal(Some 200, failure.StatusCode)
        Assert.Equal(Some "req_1", failure.Http.Value.RequestId)
        Assert.Equal((error.Split("data: ")[1]).TrimEnd(), failure.Http.Value.Body)
    }

[<Fact>]
let ``Data that is neither an item nor an error is a decode error`` () =
    task {
        let client, _ = client (fun _ -> events "data: {\"other\":1}\n\n")
        use _ = client
        let! received = items client

        match received with
        | [ Error(Decode _) ] -> ()
        | other -> failwith $"expected one decode error, got %A{other}"
    }

[<Theory>]
[<InlineData("""{"error":{"message":"Slow down","type":"requests","code":"rate_limit_exceeded"}}""")>]
[<InlineData("""{"message":"Slow down"}""")>]
[<InlineData("slow down")>]
[<InlineData("")>]
let ``An error keeps the body, and its message quotes it`` (body: string) =
    task {
        let client, _ = clientWith { options with MaxRetries = 0 } (fun _ -> reply 429 body)
        use _ = client
        let! result = client.Things.Retrieve "t1"

        match failed result with
        | RateLimited e as error ->
            Assert.Equal(body, e.Body)
            Assert.StartsWith("HTTP 429", error.Message)
            Assert.Contains(body, error.Message)
        | other -> failwith $"expected RateLimited, got {other}"
    }

[<Fact>]
let ``Logs each attempt without the query or credentials`` () =
    task {
        let attempts = ResizeArray<ApiAttempt>()

        let client, _ =
            clientWith
                { options with
                    MaxRetries = 1
                    Log = Some(fun attempt -> lock attempts (fun () -> attempts.Add attempt)) }
                (fun n -> if n = 1 then reply 503 "{}" else reply 200 """{"data":[]}""")

        use _ = client
        let! list = client.Things.List("r", ids = [ "a" ])
        ok list |> ignore
        Assert.Equal(2, attempts.Count)
        let first, second = attempts[0], attempts[1]
        Assert.Equal(("things.list", "GET", "https://torture.test/v1/things", 0), (first.Operation, first.Method, first.Url, first.Attempt))
        Assert.Equal(Some 503, first.StatusCode)
        Assert.True(first.RetryIn.IsSome, "the first attempt is retried")
        Assert.Equal(None, first.Error)
        Assert.Equal((1, Some 200, None), (second.Attempt, second.StatusCode, second.RetryIn))
        Assert.DoesNotContain("token", sprintf "%A" first)
    }

[<Fact>]
let ``Logs a connection failure`` () =
    task {
        let attempts = ResizeArray<ApiAttempt>()
        let server = refusing ()

        use client =
            connect
                server
                { options with
                    MaxRetries = 0
                    Log = Some(fun attempt -> lock attempts (fun () -> attempts.Add attempt)) }

        let! result = client.Things.Retrieve "t1"

        match failed result with
        | Network _ -> ()
        | other -> failwith $"expected Network, got {other}"

        let attempt = Assert.Single attempts
        Assert.Equal(None, attempt.StatusCode)
        Assert.Contains("refused", attempt.Error.Value)
    }

[<Fact>]
let ``A bodiless success is None where the spec allows it`` () =
    task {
        let client, _ =
            client (fun n -> if n = 1 then new HttpResponseMessage(HttpStatusCode.Accepted) else reply 200 """{"id":"j1"}""")

        use _ = client
        let! empty = client.Jobs.Retrieve "j1"
        Assert.Equal(None, ok empty)
        let! job = client.Jobs.Retrieve "j1"
        Assert.Equal(Some "j1", ok job |> Option.map _.Id)
    }

[<Fact>]
let ``Honors retry-after-ms`` () =
    task {
        let client, server =
            client (fun n ->
                if n > 1 then
                    reply 200 thingJson
                else
                    let response = reply 429 "{}"
                    response.Headers.TryAddWithoutValidation("retry-after-ms", "1") |> ignore
                    response)

        use _ = client
        let clock = Stopwatch.StartNew()
        let! thing = client.Things.Retrieve "t1"
        ok thing |> ignore
        Assert.Equal(2, server.Count)
        // The backoff would wait at least 250 ms.
        Assert.InRange(clock.Elapsed, TimeSpan.Zero, TimeSpan.FromMilliseconds 200.0)
    }

[<Fact>]
let ``Connection failures are retried, then a network error`` () =
    task {
        let server = refusing ()
        use client = connect server { options with MaxRetries = 1 }
        let! result = client.Things.Retrieve "t1"

        match failed result with
        | Network(:? HttpRequestException) -> ()
        | other -> failwith $"expected Network of an HttpRequestException, got {other}"

        Assert.Equal(2, server.Count)
    }

[<Fact>]
let ``Undecodable responses are decode errors`` () =
    task {
        let client, _ = client (fun _ -> reply 200 "not json")
        use _ = client
        let! result = client.Things.Retrieve "t1"

        match failed result with
        | Decode(_, body) -> Assert.Equal("not json", body)
        | other -> failwith $"expected Decode, got {other}"
    }

[<Fact>]
let ``Honors Retry-After`` () =
    task {
        let client, server =
            client (fun n ->
                if n > 1 then
                    reply 200 thingJson
                else
                    let response = reply 429 "{}"
                    response.Headers.TryAddWithoutValidation("Retry-After", "1") |> ignore
                    response)

        use _ = client
        let clock = Stopwatch.StartNew()
        let! thing = client.Things.Retrieve "t1"
        ok thing |> ignore
        Assert.InRange(clock.Elapsed, TimeSpan.FromSeconds 0.9, TimeSpan.FromSeconds 30.0)
        Assert.Equal(2, server.Count)
    }

[<Fact>]
let ``Per-call max retries and timeout`` () =
    task {
        let server =
            new Server(fun _ _ ct ->
                task {
                    do! Task.Delay(System.Threading.Timeout.Infinite, ct)
                    return reply 200 "{}"
                })

        use client = connect server { options with MaxRetries = 1 }

        let! timedOut =
            client.Things.Retrieve(
                "t1",
                requestOptions = { RequestOptions.Default with Timeout = Some(TimeSpan.FromMilliseconds 20.0) }
            )

        Assert.Equal(ApiError.Timeout, failed timedOut)
        // A timed-out attempt of an idempotent request is retried, as the README says.
        Assert.Equal(2, server.Count)

        let! once =
            client.Things.Retrieve(
                "t1",
                requestOptions =
                    { RequestOptions.Default with
                        Timeout = Some(TimeSpan.FromMilliseconds 20.0)
                        MaxRetries = Some 0 }
            )

        Assert.Equal(ApiError.Timeout, failed once)
        Assert.Equal(3, server.Count)
    }

[<Fact>]
let ``Cancellation stops retries`` () =
    task {
        use cancel = new CancellationTokenSource()

        let client, server =
            client (fun _ ->
                cancel.Cancel()
                reply 503 "{}")

        use _ = client

        let! thrown =
            task {
                try
                    let! _ = client.Things.Retrieve("t1", cancellationToken = cancel.Token)
                    return false
                with :? OperationCanceledException ->
                    return true
            }

        Assert.True(thrown, "a cancelled call throws OperationCanceledException")
        Assert.Equal(1, server.Count)
    }

[<Fact>]
let ``Returns binary and text bodies`` () =
    task {
        let binary, _ =
            client (fun _ -> new HttpResponseMessage(HttpStatusCode.OK, Content = new ByteArrayContent([| 1uy; 2uy; 3uy |])))

        use _ = binary
        let! download = binary.Things.Download "t1"
        use body = ok download
        let! bytes = body.ReadAsBytes()
        Assert.Equal<byte[]>([| 1uy; 2uy; 3uy |], ok bytes)

        let textClient, _ =
            client (fun _ -> new HttpResponseMessage(HttpStatusCode.OK, Content = new StringContent("a,b\n1,2\n", Encoding.UTF8, "text/csv")))

        use _ = textClient
        let! csv = textClient.Things.ExportCsv "t1"
        Assert.Equal("a,b\n1,2\n", ok csv)
    }

[<Fact>]
let ``Errors are their status case with a typed body`` () =
    task {
        let client, _ =
            client (fun n ->
                let response = reply (if n = 1 then 422 else 404) """{"message":"invalid","fields":{"name":["empty"]}}"""
                response.Headers.TryAddWithoutValidation("x-request-id", "req_1") |> ignore
                response)

        use _ = client
        let! created = client.Things.Create(ThingCreate.Create(Kind.Alpha, ""))

        match failed created with
        | UnprocessableEntity e ->
            let error = e.TryDecode<ValidationError>()
            Assert.Equal<string list>([ "empty" ], error.Value.Fields.Value["name"])
            Assert.Equal(Some "req_1", e.RequestId)
        | other -> failwith $"expected UnprocessableEntity, got {other}"

        let! missing = client.Things.Retrieve "t1"

        match failed missing with
        | NotFound e ->
            Assert.Equal(None, e.TryDecode<Problem>())
            use body = JsonDocument.Parse e.Body
            Assert.Equal("invalid", body.RootElement.GetProperty("message").GetString())
        | other -> failwith $"expected NotFound, got {other}"
    }
