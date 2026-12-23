// The F# SDK of features.yaml against mock_server.py: run.sh fsharp <sdk-dir>.
module Smoke

open System
open System.Collections.Generic
open System.Diagnostics
open System.Net.Http
open System.Text.Json
open System.Threading
open FSharp.Control
open Features
open Features.Models

let serverUrl = Environment.GetEnvironmentVariable "FEATURES_URL"

let equal expected actual =
    if expected <> actual then
        failwith $"expected %A{expected}, got %A{actual}"

let check condition message =
    if not condition then
        failwith message

let ok (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got {error}"

let failed (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> failwith $"expected an error, got %A{value}"
    | Error error -> error

/// The ids of every item, failing on an error.
let ids (items: IAsyncEnumerable<Result<'T, ApiError>>) (id: 'T -> string) =
    task {
        let! all = TaskSeq.toListAsync items
        return all |> List.map (ok >> id) |> String.concat ","
    }

let options = { FeaturesClientOptions.Default with BaseUrl = Some serverUrl; Token = Some "tok" }

let scenarioId name = $"fsharp-{name}-{Guid.NewGuid ():N}"

let attempts (id: string) =
    task {
        use http = new HttpClient ()
        let! text = http.GetStringAsync ($"{serverUrl}/__server/attempts/{id}")
        use document = JsonDocument.Parse text
        return document.RootElement.GetProperty("attempts").GetInt32 ()
    }

let run () =
    task {
        use client = new FeaturesClient (options)
        let! health = client.Account.CheckHealth ()
        equal "||" (ok health).Status
        let! machine = client.Account.RetrieveMachine ()
        equal "Bearer tok||" (ok machine).Status

        // The three paging styles.
        let! widgets = ids (client.Widgets.ListAll ()) _.Id
        equal "w1,w2,w3" widgets
        let! events = ids (client.Widgets.ListEventsAll ("w1", kind = "created")) _.Id
        equal "e1,e2,e3" events
        let! gadgets = ids (client.Gadgets.ListAll ()) _.Id
        equal "g1,g2,g3" gadgets
        let! records = ids (client.Records.ListAll ()) _.Id
        equal "r1,r2,r3" records

        // Properties the SDK does not know are kept, and sent back.
        let! first = client.Widgets.List ()
        let widget = (ok first).Data.Head
        equal "red" (widget.AdditionalProperties["color"].Element.GetString ())
        let text = Json.serialize widget
        equal """{"id":"w1","name":"w1","color":"red"}""" text
        equal widget (Json.deserialize<Widget> text)

        // Credentials.
        use basic =
            new FeaturesClient ({ options with Token = None; BasicAuth = Some ("u", "p") })

        let! session = basic.Account.CreateSession ()
        equal "Basic dTpw||" (ok session).Status

        use keyed =
            new FeaturesClient ({ options with Token = None; ApiKeys = Map [ "api_key", "k" ] })

        let! keyedWidgets = ids (keyed.Widgets.ListAll ()) _.Id
        equal "w1,w2,w3" keyedWidgets

        use anonymous = new FeaturesClient ({ options with Token = None })
        let! denied = anonymous.Widgets.List ()

        match failed denied with
        | Unauthorized e ->
            equal (Some "req_mock") e.RequestId
            use body = JsonDocument.Parse e.Body
            equal "unauthorized" (body.RootElement.GetProperty("error").GetString ())
        | other -> failwith $"expected Unauthorized, got {other}"

        // OAuth2 client credentials: one token per client, renewed once when the API rejects it.
        let oauth id secret inBody token =
            new FeaturesClient (
                { options with
                    Token = token
                    ClientId = Some id
                    ClientSecret = Some secret
                    OAuthClientAuthInBody = inBody
                    MaxRetries = 0 }
            )

        let secret = "p@ss word"
        let cachedId = scenarioId "oauth"

        do!
            task {
                use cached = oauth cachedId secret false None
                let! first = cached.Account.RetrieveMachine ()
                equal $"Bearer at-{cachedId}-1||" (ok first).Status
                let! second = cached.Account.RetrieveMachine ()
                equal $"Bearer at-{cachedId}-1||" (ok second).Status
            }

        let! n = attempts cachedId
        equal 1 n

        let bodyId = scenarioId "oauth-body"
        use inBody = oauth bodyId secret true None
        let! fromBody = inBody.Account.RetrieveMachine ()
        equal $"Bearer at-{bodyId}-1||" (ok fromBody).Status

        let revokedId = scenarioId "oauth-revoked"
        use revoked = oauth revokedId secret false None
        let! renewed = revoked.Account.RetrieveMachine ()
        equal $"Bearer at-{revokedId}-2||" (ok renewed).Status
        let! n = attempts revokedId
        equal 2 n

        let concurrentId = scenarioId "oauth-concurrent"
        use concurrent = oauth concurrentId secret false None

        let! both =
            Threading.Tasks.Task.WhenAll (concurrent.Account.RetrieveMachine (), concurrent.Account.RetrieveMachine ())

        for result in both do
            equal $"Bearer at-{concurrentId}-1||" (ok result).Status

        let! n = attempts concurrentId
        equal 1 n

        use invalid = oauth (scenarioId "oauth-bad") "wrong" false None
        let! rejected = invalid.Account.RetrieveMachine ()

        match failed rejected with
        | Unauthorized e ->
            use body = JsonDocument.Parse e.Body
            equal "invalid_client" (body.RootElement.GetProperty("error").GetString ())
        | other -> failwith $"expected Unauthorized, got {other}"

        use withToken = oauth cachedId secret false (Some "tok")
        let! tokenFirst = withToken.Account.RetrieveMachine ()
        equal "Bearer tok||" (ok tokenFirst).Status

        // Per-call options: headers replace those of the operation, then retries, the idempotency key
        // and a timeout of each attempt, the wait between them not counted.
        let! traced =
            client.EncodingApi.ListScenariosHeaders (
                "acme",
                xTraceId = "t1",
                requestOptions = { RequestOptions.Default with Headers = [ "x-trace-id", "t2" ] }
            )

        equal "acme|t2" (ok traced).Status

        let onceCall = scenarioId "flaky-call"

        let! unretried =
            client.Retries.RetrieveScenariosFlaky (
                onceCall,
                requestOptions = { RequestOptions.Default with MaxRetries = Some 0 }
            )

        equal (Some 503) (failed unretried).StatusCode
        let! n = attempts onceCall
        equal 1 n

        let keyed = scenarioId "idempotent-call"

        let! createdWithKey =
            client.Retries.ScenariosIdempotent (
                Payment.Create 5,
                keyed,
                "idem-1",
                requestOptions = { RequestOptions.Default with IdempotencyKey = Some "idem-2" }
            )

        equal "attempts=2;key=idem-2" (ok createdWithKey).Status

        let slowly = scenarioId "rate-limited-call"

        let! waited =
            client.Retries.RetrieveScenariosRateLimited (
                slowly,
                requestOptions = { RequestOptions.Default with Timeout = Some (TimeSpan.FromSeconds 1.5) }
            )

        equal "attempt=2" (ok waited).Status

        // Cancellation throws, as in every .NET API.
        use cancelled = new CancellationTokenSource ()
        cancelled.Cancel ()

        let! thrown =
            task {
                try
                    let! _ = client.Records.List (cancellationToken = cancelled.Token)
                    return false
                with :? OperationCanceledException ->
                    return true
            }

        check thrown "a cancelled call throws OperationCanceledException"

        // Retry-After in seconds.
        let flaky = scenarioId "flaky"
        let clock = Stopwatch.StartNew ()
        let! retried = client.Retries.RetrieveScenariosFlaky (flaky)
        equal "attempt=2" (ok retried).Status
        check (clock.Elapsed >= TimeSpan.FromSeconds 0.9) $"Retry-After: 1 is waited for, took {clock.Elapsed}"
        let! n = attempts flaky
        equal 2 n

        // Without retries.
        use once = new FeaturesClient ({ options with MaxRetries = 0 })
        let onceId = scenarioId "flaky-once"
        let! unavailable = once.Retries.RetrieveScenariosFlaky (onceId)

        match failed unavailable with
        | ServerError e ->
            equal 503 e.Status
            equal (Some "req_mock") e.RequestId
        | other -> failwith $"expected ServerError, got {other}"

        let! n = attempts onceId
        equal 1 n

        // Retry-After as an HTTP date.
        let limited = scenarioId "rate-limited"
        let! limitedResult = client.Retries.RetrieveScenariosRateLimited (limited)
        equal "attempt=2" (ok limitedResult).Status

        // Retries are exhausted.
        let down = scenarioId "unavailable"
        let! exhausted = client.Retries.RetrieveScenariosUnavailable (down)
        equal (Some 503) (failed exhausted).StatusCode
        let! n = attempts down
        equal 3 n

        // The idempotency key survives the retry.
        let idempotent = scenarioId "idempotent"
        let! created = client.Retries.ScenariosIdempotent (Payment.Create 5, idempotent, "idem-1")
        equal "attempts=2;key=idem-1" (ok created).Status

        // Each error status has its case, and its body decodes as the declared model.
        for code, expected in
            [
                400, "BadRequest"
                401, "Unauthorized"
                403, "Forbidden"
                404, "NotFound"
                409, "Conflict"
                422, "UnprocessableEntity"
            ] do
            let! result = client.Errors.RetrieveScenarioStatus (code)
            let error = failed result
            equal expected ((sprintf "%A" error).Split(' ', '\n') |> Array.head)
            equal (Some code) error.StatusCode
            let body = error.Http.Value.TryDecode<JsonElement>().Value
            equal $"status {code}" (body.GetProperty("error").GetString ())

        // An error of a later page ends the items.
        let! paged = TaskSeq.toListAsync (client.Errors.ListScenariosPagesAll ())
        equal
            [ "p1"; "p2" ]
            (paged
             |> List.choose (
                 function
                 | Ok w -> Some w.Id
                 | Error _ -> None
             ))

        match List.last paged with
        | Error (Conflict e) -> equal 409 e.Status
        | other -> failwith $"expected a Conflict ending the pages, got %A{other}"

        // Server-sent events: comments yield nothing, data lines join, the id persists and a
        // retry applies to its own event.
        let! topic = client.Streaming.RetrieveEventsStream(topic = "news")
        use topic = ok topic
        let! events = TaskSeq.toListAsync topic
        equal
            [ { Event = "greeting"; Data = "news"; Id = Some "1"; Retry = None }
              { Event = "message"; Data = "line1\nline2"; Id = Some "1"; Retry = None }
              { Event = "message"; Data = "{\"n\": 3}"; Id = Some "3"; Retry = Some 1500 } ]
            (events |> List.map ok)
        equal (Some "3") topic.LastEventId

        // Events split across chunks anywhere, even inside a CRLF.
        let! chunked = client.Streaming.RetrieveScenariosSse()
        use chunked = ok chunked
        let! events = TaskSeq.toListAsync chunked
        equal
            [ { Event = "message"; Data = "first"; Id = None; Retry = None }
              { Event = "tick"; Data = "line1\nline2"; Id = Some "7"; Retry = None }
              { Event = "message"; Data = "{\"n\": 3}"; Id = Some "7"; Retry = Some 2500 }
              { Event = "message"; Data = "tail"; Id = Some "7"; Retry = None } ]
            (events |> List.map ok)

        match! client.Streaming.RetrieveScenariosSseError() with
        | Error(Forbidden e) -> equal 403 e.Status
        | other -> failwith $"expected a Forbidden stream, got %A{other}"

        // The `_stream` twin asks for events and decodes their data until `[DONE]`.
        let completion = CompletionRequest.Create "hi"
        let! answer = client.Streaming.CreateCompletion completion
        equal "HI" (ok answer).Text
        let! chunks = client.Streaming.CreateCompletionStream completion
        use chunks = ok chunks
        let! deltas = TaskSeq.toListAsync chunks
        equal "h,i" (deltas |> List.map (fun c -> (ok c).Delta) |> String.concat ",")
        equal (Some "message") (chunks.LastEvent |> Option.map (fun e -> e.Event))

        // Multipart: files, scalars, JSON objects and repeated list items.
        let! uploaded =
            client.Streaming.UploadFile
                { File = Upload.FromBytes(Text.Encoding.UTF8.GetBytes "hello", "a.txt", "text/plain")
                  Name = "doc"
                  Count = Some 2
                  Meta = Some(Health.Create "ok")
                  Tags = Some [ "a"; "b" ] }
        equal
            "count=::2;file=a.txt:text/plain:hello;meta=:application/json:{\"status\":\"ok\"};name=::doc;tags=::a;tags=::b"
            (ok uploaded).Status

        // Binary bodies, as bytes or a stream, of the declared media type by default.
        let! raw = client.Streaming.UploadContent("f1", Upload.FromBytes(Text.Encoding.UTF8.GetBytes "raw bytes"))
        equal "application/octet-stream:raw bytes" (ok raw).Status
        use streamed = new IO.MemoryStream(Text.Encoding.UTF8.GetBytes "streamed")
        let! sent = client.Streaming.UploadContent("f1", Upload.FromStream streamed)
        equal "application/octet-stream:streamed" (ok sent).Status
        let! image = client.Wire.UpdateImage("42", Upload.FromBytes(Text.Encoding.UTF8.GetBytes "png"))
        equal "42:image/png:png" (ok image).Status

        // Binary responses, read as they arrive.
        let all = [| for i in 0..255 -> byte i |]
        let! blob = client.Content.DownloadBlob()
        use blob = ok blob
        equal (Some "application/octet-stream") blob.ContentType
        let! stream = blob.OpenStream()
        let first = Array.zeroCreate<byte> 32
        do! stream.ReadExactlyAsync(first, 0, 32)
        equal all[..31] first
        let! rest = blob.ReadAsBytes()
        equal all[32..] (ok rest)
        let file = IO.Path.GetTempFileName()
        let! blob = client.Content.DownloadBlob()
        use blob = ok blob
        let! written = blob.WriteToFile file
        ok written
        equal all (IO.File.ReadAllBytes file)
        IO.File.Delete file
        let! png = client.Content.DownloadImage()
        use png = ok png
        let! bytes = png.ReadAsBytes()
        equal 24 (ok bytes).Length

        // PATCH bodies tell `null` from absent.
        let patch = { ItemPatch.Create () with Name = Some "renamed"; Note = Skippable.Include None }
        equal """{"name":"renamed","note":null}""" (Json.serialize patch)
        equal """{}""" (Json.serialize (ItemPatch.Create ()))

        printfn "fsharp smoke: ok"
    }

[<EntryPoint>]
let main _ =
    run().GetAwaiter().GetResult ()
    0