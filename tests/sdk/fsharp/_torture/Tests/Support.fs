/// The mock server and helpers of HttpTests and BinaryTests, on the SDK of tests/fixtures/torture.yaml.
module HttpSupport

open System
open System.Net
open System.Net.Http
open System.Text
open System.Threading
open System.Threading.Tasks
open Torture

let thingJson =
    """{"id":"t1","name":"n","created_at":"2024-01-02T03:04:05Z","kind":"alpha","count":1,"nullable_required":null,"tags":[],"metadata":{},"attrs":{}}"""

/// Answers each request with `respond`, given the number of the request (from 1), the request and
/// the token of the call, and keeps every request with its body.
[<Sealed>]
type Server(respond: int -> HttpRequestMessage -> CancellationToken -> Task<HttpResponseMessage>) =
    inherit HttpMessageHandler()

    let seen = ResizeArray<HttpRequestMessage * string>()

    /// The requests so far, with their bodies.
    member _.Seen = lock seen (fun () -> List.ofSeq seen)

    /// How many requests came in.
    member _.Count = lock seen (fun () -> seen.Count)

    override _.SendAsync(request, cancellationToken) =
        task {
            let! body =
                if isNull request.Content then
                    Task.FromResult ""
                else
                    request.Content.ReadAsStringAsync(cancellationToken)

            let n =
                lock seen (fun () ->
                    seen.Add((request, body))
                    seen.Count)

            return! respond n request cancellationToken
        }

/// A JSON response of `status`.
let reply (status: int) (body: string) =
    new HttpResponseMessage(
        enum<HttpStatusCode> status,
        Content = new StringContent(body, Encoding.UTF8, "application/json")
    )

/// The options of the tests: a base URL with a path, and a token.
let options =
    { TortureClientOptions.Default with
        BaseUrl = Some "https://torture.test/v1"
        Token = Some "token" }

/// A client sending through `server`.
let connect (server: Server) (options: TortureClientOptions) =
    new TortureClient({ options with HttpClient = Some(new HttpClient(server)) })

/// A client of `options` whose server answers request `n` with `respond n`.
let clientWith (options: TortureClientOptions) (respond: int -> HttpResponseMessage) =
    let server = new Server(fun n _ _ -> Task.FromResult(respond n))
    connect server options, server

/// A client of the test options whose server answers request `n` with `respond n`.
let client respond = clientWith options respond

/// The values of the request header `name`, joined with commas.
let header (request: HttpRequestMessage) (name: string) =
    match request.Headers.TryGetValues name with
    | true, values -> Some(String.Join(",", values))
    | _ -> None

/// The value of a result, failing on an error.
let ok (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got %A{error}"

/// The error of a result, failing on a value.
let failed (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> failwith $"expected an error, got %A{value}"
    | Error error -> error
