/// What the SDK puts on the wire and how it reads what comes back, over real sockets.
module WireTests

open System
open System.Diagnostics
open System.Globalization
open System.Text.Json
open System.Threading
open System.Threading.Tasks
open Xunit
open Torture
open Torture.Models
open WireServer

let private thingJson =
    """{"id":"t1","name":"n","created_at":"2024-01-02T03:04:05Z","kind":"alpha","count":1,
"nullable_required":null,"tags":[],"metadata":{},"attrs":{}}"""

let private ok () = reply 200 thingJson

let private unavailable () =
    { reply 503 """{"error":"unavailable"}""" with
        Headers = [ "retry-after", "0" ] }

let private client (server: RawServer) (prefix: string) (token: string option) (configure: TortureClientOptions -> TortureClientOptions) =
    new TortureClient(
        configure
            { TortureClientOptions.Default with
                BaseUrl = Some(server.Url + prefix)
                Token = token
                MaxRetries = 0 }
    )

let private defaultClient server = client server "/v1" (Some "token") id

let private value (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got {error}"

let private failure (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> failwith $"expected an error, got %A{value}"
    | Error error -> error

let private http (error: ApiError) =
    match error.Http with
    | Some e -> e
    | None -> failwith $"expected an error response, got {error}"

let private caseName (value: obj) =
    (Microsoft.FSharp.Reflection.FSharpValue.GetUnionFields(value, value.GetType()) |> fst).Name

[<Theory>]
[<InlineData("plain", "plain")>]
[<InlineData("sp ace", "sp%20ace")>]
[<InlineData("sl/ash", "sl%2Fash")>]
[<InlineData("q?mark", "q%3Fmark")>]
[<InlineData("per%cent", "per%25cent")>]
[<InlineData("ha#sh", "ha%23sh")>]
[<InlineData("lit%25eral", "lit%2525eral")>]
[<InlineData("a+b", "a%2Bb")>]
[<InlineData("héllo wörld ✓", "h%C3%A9llo%20w%C3%B6rld%20%E2%9C%93")>]
[<InlineData("🎉", "%F0%9F%8E%89")>]
[<InlineData("%2e%2e", "%252e%252e")>]
[<InlineData("a/../b", "a%2F..%2Fb")>]
[<InlineData("a;b,c=d&e", "a%3Bb%2Cc%3Dd%26e")>]
let ``Path parameters are escaped on the wire`` (raw: string, encoded: string) =
    task {
        use server = new RawServer(fun _ -> ok ())
        use client = defaultClient server
        let! result = client.Things.Retrieve raw
        value result |> ignore
        let request = Assert.Single server.Seen
        Assert.Equal($"GET /v1/things/{encoded} HTTP/1.1", request.Line)
    }

/// Fails when the call neither returns an error nor raises.
let private refused (call: unit -> Task<Result<'T, ApiError>>) =
    task {
        let! outcome =
            task {
                try
                    let! result = call ()
                    return Result.isError result
                with
                | :? OperationCanceledException -> return false
                | _ -> return true
            }

        Assert.True(outcome, "the call is refused")
    }

[<Theory>]
[<InlineData(".")>]
[<InlineData("..")>]
let ``Dot segments are refused before anything is sent`` (segment: string) =
    task {
        use server = new RawServer(fun _ -> ok ())
        use client = defaultClient server
        do! refused (fun () -> client.Things.Retrieve segment)
        do! refused (fun () -> client.Things.Update(segment, ThingPatch.Create()))
        Assert.Empty server.Seen
    }

[<Fact>]
let ``Query values are escaped on the wire`` () =
    task {
        use server = new RawServer(fun _ -> reply 200 """{"data":[]}""")
        use client = defaultClient server

        let! result =
            client.Things.List("r", ids = [ "a&b"; "c d"; "é"; "100%"; "x=y"; "a+b"; "x#y"; "q?" ])

        value result |> ignore
        let request = Assert.Single server.Seen

        Assert.Equal(
            "GET /v1/things?ids=a%26b&ids=c%20d&ids=%C3%A9&ids=100%25&ids=x%3Dy&ids=a%2Bb&ids=x%23y&ids=q%3F HTTP/1.1",
            request.Line
        )
    }

[<Fact>]
let ``The required header is sent and the optional one only when given`` () =
    task {
        use server = new RawServer(fun _ -> reply 200 """{"data":[]}""")
        use client = defaultClient server
        let! first = client.Things.List "r1"
        value first |> ignore
        let! second = client.Things.List("r2", xTraceId = "t2")
        value second |> ignore
        let seen = server.Seen
        Assert.Equal(Some "r1", seen[0].Header "X-Required")
        Assert.Equal(None, seen[0].Header "X-Trace-Id")
        Assert.Equal(Some "r2", seen[1].Header "X-Required")
        Assert.Equal(Some "t2", seen[1].Header "X-Trace-Id")
    }

[<Theory>]
[<InlineData("/api/v2")>]
[<InlineData("/api/v2/")>]
let ``The base URL path prefix is kept`` (prefix: string) =
    task {
        use server =
            new RawServer(fun request ->
                if request.Line.Contains("/things/") then
                    ok ()
                else
                    reply 200 """{"data":[]}""")

        use client = client server prefix (Some "token") id
        let! thing = client.Things.Retrieve "t1"
        value thing |> ignore
        let! list = client.Things.List "r"
        value list |> ignore
        Assert.Equal("GET /api/v2/things/t1 HTTP/1.1", server.Seen[0].Line)
        Assert.Equal("GET /api/v2/things HTTP/1.1", server.Seen[1].Line)
    }

[<Fact>]
let ``An unauthenticated call sends no credentials and returns the auth error`` () =
    task {
        use server = new RawServer(fun _ -> reply 401 """{"error":"unauthorized"}""")
        use anonymous = client server "/v1" None id
        let! denied = anonymous.Things.Retrieve "t1"
        Assert.Equal(None, server.Seen[0].Header "Authorization")

        match failure denied with
        | Unauthorized e ->
            Assert.Equal(401, e.Status)
            use body = JsonDocument.Parse e.Body
            Assert.Equal("unauthorized", body.RootElement.GetProperty("error").GetString())
        | other -> failwith $"expected Unauthorized, got {other}"

        use authenticated = client server "/v1" (Some "tok") id
        let! rejected = authenticated.Things.Retrieve "t1"
        Assert.Equal("Unauthorized", caseName (failure rejected))
        Assert.Equal(Some "Bearer tok", server.Seen[1].Header "Authorization")
    }

[<Theory>]
[<InlineData(400, "BadRequest")>]
[<InlineData(401, "Unauthorized")>]
[<InlineData(403, "Forbidden")>]
[<InlineData(404, "NotFound")>]
[<InlineData(409, "Conflict")>]
[<InlineData(422, "UnprocessableEntity")>]
[<InlineData(429, "RateLimited")>]
[<InlineData(500, "ServerError")>]
[<InlineData(503, "ServerError")>]
[<InlineData(418, "Status")>]
let ``Error statuses are their case with the request id`` (status: int, case: string) =
    task {
        use server =
            new RawServer(fun _ ->
                { reply status """{"message":"m"}""" with
                    Headers = [ "x-request-id", "req_9" ] })

        use client = defaultClient server
        let! result = client.Things.Retrieve "t1"
        let error = failure result
        Assert.Equal(case, caseName error)
        let e = http error
        Assert.Equal(status, e.Status)
        Assert.Equal(Some "req_9", e.RequestId)
        Assert.Equal("""{"message":"m"}""", e.Body)
        Assert.Single server.Seen |> ignore
    }

[<Fact>]
let ``The request id comes from either header`` () =
    task {
        use server =
            new RawServer(fun request ->
                match request.Number with
                | 1 -> { reply 500 "{}" with Headers = [ "request-id", "alt" ] }
                | 2 ->
                    { reply 500 "{}" with
                        Headers = [ "request-id", "alt"; "x-request-id", "main" ] }
                | _ -> reply 500 "{}")

        use client = defaultClient server
        let ids = ResizeArray()

        for _ in 1..3 do
            let! result = client.Things.Retrieve "t1"

            match failure result with
            | ServerError e -> ids.Add e.RequestId
            | other -> failwith $"expected ServerError, got {other}"

        Assert.Equal<string option list>([ Some "alt"; Some "main"; None ], List.ofSeq ids)
    }

[<Fact>]
let ``Error bodies that are not JSON or empty are kept as text`` () =
    task {
        use server =
            new RawServer(fun request ->
                match request.Number with
                | 1 ->
                    { reply 502 "<html>Bad Gateway</html>" with
                        ContentType = "text/html" }
                | 2 -> reply 500 ""
                | 3 -> reply 404 """{"unexpected":[1]}"""
                | _ -> reply 422 """{"message":5}""")

        use client = defaultClient server

        let! html = client.Things.Retrieve "t1"

        match failure html with
        | ServerError e as error ->
            Assert.Equal("<html>Bad Gateway</html>", e.Body)
            Assert.Equal(None, e.TryDecode<Problem>())
            Assert.Contains("502", error.Message)
            Assert.Equal(None, e.RequestId)
        | other -> failwith $"expected ServerError, got {other}"

        let! empty = client.Things.Retrieve "t1"

        match failure empty with
        | ServerError e ->
            Assert.Equal("", e.Body)
            Assert.Equal(None, e.TryDecode<Problem>())
        | other -> failwith $"expected ServerError, got {other}"

        let! other = client.Things.Retrieve "t1"

        match failure other with
        | NotFound e ->
            use body = JsonDocument.Parse e.Body
            Assert.Equal(1, body.RootElement.GetProperty("unexpected").GetArrayLength())
            Assert.Equal(None, e.TryDecode<Problem>())
        | other -> failwith $"expected NotFound, got {other}"

        // The declared schema of a 422 does not fit this body: it stays JSON.
        let! mismatch = client.Things.Create(ThingCreate.Create(Kind.Alpha, "n"))

        match failure mismatch with
        | UnprocessableEntity e ->
            use body = JsonDocument.Parse e.Body
            Assert.Equal(5, body.RootElement.GetProperty("message").GetInt32())
            Assert.Equal(None, e.TryDecode<ValidationError>())
        | other -> failwith $"expected UnprocessableEntity, got {other}"
    }

[<Fact>]
let ``Unknown fields of a response are tolerated`` () =
    task {
        use server =
            new RawServer(fun request ->
                if request.Line.StartsWith "POST" then
                    reply 200 """{"type":"circle","radius":2,"extra":true}"""
                else
                    reply
                        200
                        """{"id":"t1","name":"n","created_at":"2024-01-02T03:04:05Z","kind":"alpha","count":1,
"nullable_required":null,"tags":[],"metadata":{},"attrs":{},
"nested_map":{"a":[{"line1":"l","zip":"z"}]},"brand_new":{"deep":[1,{"x":null}]}}""")

        use client = defaultClient server
        let! result = client.Things.Retrieve "t1"
        let thing = value result
        Assert.Equal("t1", thing.Id)
        let deep = thing.AdditionalProperties["brand_new"].Element.GetProperty("deep")
        Assert.Equal(1, deep[0].GetInt32())
        Assert.Equal("z", thing.NestedMap.Value["a"].Head.AdditionalProperties["zip"].Element.GetString())

        let! shape = client.Shapes.Create(Shape.Circle(Circle.Create(1.0, "circle")))

        match value shape with
        | Shape.Circle circle -> Assert.Equal(2.0, circle.Radius)
        | other -> failwith $"expected a circle, got %A{other}"
    }

[<Fact>]
let ``A null body of a nullable response is None`` () =
    task {
        use server =
            new RawServer(fun request ->
                if request.Number = 1 then
                    reply 200 "null"
                else
                    reply 200 """{"id":"j1"}""")

        use client = defaultClient server
        let! first = client.Jobs.Retrieve "j1"
        Assert.Equal(None, value first)
        let! second = client.Jobs.Retrieve "j1"
        Assert.Equal(Some "j1", value second |> Option.map _.Id)
    }

[<Fact>]
let ``The idempotency key and request id are the same on every attempt`` () =
    task {
        use server =
            new RawServer(fun request ->
                if request.Number = 1 then
                    unavailable ()
                else
                    reply 201 thingJson)

        use client = client server "/v1" (Some "token") (fun o -> { o with MaxRetries = 2 })
        let body = ThingCreate.Create(Kind.Alpha, "n")
        let! created = client.Things.Create body
        value created |> ignore
        let seen = server.Seen
        Assert.Equal(2, seen.Length)
        let generated = seen[0].Header "Idempotency-Key"
        Assert.StartsWith("auto_", generated.Value)
        Assert.Equal(generated, seen[1].Header "Idempotency-Key")
        Assert.Equal(seen[0].Body, seen[1].Body)
        Assert.Equal("""{"kind":"alpha","name":"n"}""", seen[0].Body)
        Assert.True((seen[0].Header "torture-req-id").IsSome)
        Assert.Equal(seen[0].Header "torture-req-id", seen[1].Header "torture-req-id")
        Assert.Equal(None, seen[0].Header "torture-retry-count")
        Assert.Equal(Some "1", seen[1].Header "torture-retry-count")

        // A key the caller gives is kept on every attempt too, and the next call gets a new one.
        let! mine =
            client.Things.Create(body, requestOptions = { RequestOptions.Default with IdempotencyKey = Some "mine" })

        value mine |> ignore
        let! next = client.Things.Create body
        value next |> ignore
        let seen = server.Seen
        Assert.Equal(Some "mine", seen[2].Header "Idempotency-Key")
        Assert.NotEqual(generated, seen[3].Header "Idempotency-Key")
    }

[<Fact>]
let ``A timed out attempt is retried`` () =
    task {
        use server =
            new RawServer(fun request ->
                if request.Number = 1 then
                    { ok () with
                        Delay = Some(TimeSpan.FromSeconds 30.0) }
                else
                    ok ())

        use client =
            client server "/v1" (Some "token") (fun o ->
                { o with
                    MaxRetries = 1
                    Timeout = TimeSpan.FromMilliseconds 300.0 })

        let! result = client.Things.Retrieve "t1"
        Assert.Equal("t1", (value result).Id)
        Assert.Equal(2, server.Seen.Length)
    }

[<Fact>]
let ``Every attempt timing out returns the timeout error`` () =
    task {
        use server =
            new RawServer(fun _ ->
                { ok () with
                    Delay = Some(TimeSpan.FromSeconds 30.0) })

        use client =
            client server "/v1" (Some "token") (fun o ->
                { o with
                    MaxRetries = 1
                    Timeout = TimeSpan.FromMilliseconds 200.0 })

        let! result = client.Things.Retrieve "t1"
        Assert.Equal(ApiError.Timeout, failure result)
        Assert.Equal(2, server.Seen.Length)
    }

/// Whether `call` raised an `OperationCanceledException`.
let private cancelled (call: unit -> Task<Result<'T, ApiError>>) =
    task {
        try
            let! result = call ()
            failwith $"expected cancellation, got %A{result}"
            return false
        with :? OperationCanceledException ->
            return true
    }

[<Fact>]
let ``Cancelling while waiting to retry stops the call`` () =
    task {
        use server =
            new RawServer(fun _ ->
                { reply 429 "{}" with
                    Headers = [ "retry-after", "30" ] })

        use client = client server "/v1" (Some "token") (fun o -> { o with MaxRetries = 2 })
        use cancel = new CancellationTokenSource(TimeSpan.FromMilliseconds 500.0)
        let clock = Stopwatch.StartNew()
        let! stopped = cancelled (fun () -> client.Things.Retrieve("t1", cancellationToken = cancel.Token))
        Assert.True stopped
        Assert.InRange(clock.Elapsed, TimeSpan.Zero, TimeSpan.FromSeconds 20.0)
        Assert.Single server.Seen |> ignore
    }

[<Fact>]
let ``Cancelling while an attempt is in flight is not a timeout`` () =
    task {
        use server =
            new RawServer(fun _ ->
                { ok () with
                    Delay = Some(TimeSpan.FromSeconds 30.0) })

        use client = defaultClient server
        use cancel = new CancellationTokenSource(TimeSpan.FromMilliseconds 300.0)
        let clock = Stopwatch.StartNew()
        let! stopped = cancelled (fun () -> client.Things.Retrieve("t1", cancellationToken = cancel.Token))
        Assert.True stopped
        Assert.InRange(clock.Elapsed, TimeSpan.Zero, TimeSpan.FromSeconds 20.0)
    }

[<Fact>]
let ``Retry-After as an HTTP date is waited for`` () =
    task {
        let date = DateTimeOffset.UtcNow.AddSeconds(2.0).ToString("r", CultureInfo.InvariantCulture)

        use server =
            new RawServer(fun request ->
                if request.Number = 1 then
                    { reply 429 "{}" with
                        Headers = [ "retry-after", date ] }
                else
                    ok ())

        use client = client server "/v1" (Some "token") (fun o -> { o with MaxRetries = 2 })
        let clock = Stopwatch.StartNew()
        let! result = client.Things.Retrieve "t1"
        value result |> ignore
        Assert.InRange(clock.Elapsed, TimeSpan.FromSeconds 0.5, TimeSpan.FromSeconds 10.0)
        Assert.Equal(2, server.Seen.Length)
    }

[<Fact>]
let ``Each attempt is logged in order`` () =
    task {
        use server = new RawServer(fun request -> if request.Number = 1 then unavailable () else ok ())
        let log = ResizeArray<ApiAttempt>()

        use client =
            client server "/v1" (Some "token") (fun o ->
                { o with
                    MaxRetries = 1
                    Log = Some(fun attempt -> lock log (fun () -> log.Add attempt)) })

        let! result = client.Things.Retrieve "t1"
        value result |> ignore
        Assert.Equal<int list>([ 0; 1 ], log |> Seq.map _.Attempt |> List.ofSeq)
        Assert.Equal<int option list>([ Some 503; Some 200 ], log |> Seq.map _.StatusCode |> List.ofSeq)
        Assert.Equal(2, server.Seen.Length)
    }
