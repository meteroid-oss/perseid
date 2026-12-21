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
            equal expected ((sprintf "%A" error).Split (' ', '\n')[0])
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