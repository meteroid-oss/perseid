/// A loopback HTTP/1.1 server over raw sockets, to see the request line, headers and body exactly as
/// the SDK sent them. Every request gets its own connection, closed after the reply.
module WireServer

open System
open System.Collections.Generic
open System.Globalization
open System.IO
open System.Net
open System.Net.Sockets
open System.Text
open System.Threading
open System.Threading.Tasks

/// One request as it came in.
type Request =
    { Number: int
      Line: string
      Headers: IReadOnlyDictionary<string, string>
      Body: string }

    /// The header `name`, when the request has it.
    member this.Header(name: string) =
        match this.Headers.TryGetValue name with
        | true, value -> Some value
        | _ -> None

/// What to answer, after an optional delay.
type Reply =
    { Status: int
      Body: string
      Headers: (string * string) list
      Delay: TimeSpan option
      ContentType: string }

/// A 200 of `body`.
let reply status body =
    { Status = status
      Body = body
      Headers = []
      Delay = None
      ContentType = "application/json" }

type RawServer(respond: Request -> Reply) =
    let listener = new TcpListener(IPAddress.Loopback, 0)
    let seen = List<Request>()
    let stop = new CancellationTokenSource()

    let read (stream: NetworkStream) =
        task {
            let data = new MemoryStream()
            let chunk = Array.zeroCreate<byte> 4096
            let mutable finished = false
            let mutable closed = false
            let mutable endAt = -1

            while not finished && not closed do
                let text = Encoding.Latin1.GetString(data.GetBuffer(), 0, int data.Length)
                endAt <- text.IndexOf("\r\n\r\n", StringComparison.Ordinal)

                if endAt >= 0 then
                    finished <- true
                else
                    let! count = stream.ReadAsync(chunk, 0, chunk.Length, stop.Token)

                    if count = 0 then closed <- true else data.Write(chunk, 0, count)

            if closed then
                return None
            else
                let lines = Encoding.Latin1.GetString(data.GetBuffer(), 0, endAt).Split("\r\n")
                let headers = Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)

                for line in Array.skip 1 lines do
                    let colon = line.IndexOf ':'
                    let name = line.Substring(0, colon).Trim()
                    let value = line.Substring(colon + 1).Trim()

                    headers[name] <-
                        match headers.TryGetValue name with
                        | true, earlier -> $"{earlier},{value}"
                        | _ -> value

                let length =
                    match headers.TryGetValue "Content-Length" with
                    | true, declared -> Int32.Parse(declared, CultureInfo.InvariantCulture)
                    | _ -> 0

                while not closed && data.Length < int64 (endAt + 4 + length) do
                    let! count = stream.ReadAsync(chunk, 0, chunk.Length, stop.Token)

                    if count = 0 then closed <- true else data.Write(chunk, 0, count)

                if closed then
                    return None
                else
                    let body = Encoding.UTF8.GetString(data.GetBuffer(), endAt + 4, length)

                    return
                        lock seen (fun () ->
                            let request =
                                { Number = seen.Count + 1
                                  Line = lines[0]
                                  Headers = headers
                                  Body = body }

                            seen.Add request
                            Some request)
        }

    let serve (client: TcpClient) =
        task {
            use client = client

            try
                let stream = client.GetStream()

                match! read stream with
                | None -> ()
                | Some request ->
                    let answer = respond request

                    match answer.Delay with
                    | Some delay -> do! Task.Delay(delay, stop.Token)
                    | None -> ()

                    let body = Encoding.UTF8.GetBytes answer.Body
                    let head = StringBuilder($"HTTP/1.1 {answer.Status} Status\r\n")

                    head.Append(
                        $"Content-Type: {answer.ContentType}\r\nContent-Length: {body.Length}\r\nConnection: close\r\n"
                    )
                    |> ignore

                    for name, value in answer.Headers do
                        head.Append($"{name}: {value}\r\n") |> ignore

                    head.Append("\r\n") |> ignore
                    let headBytes = Encoding.ASCII.GetBytes(head.ToString())
                    do! stream.WriteAsync(headBytes, 0, headBytes.Length, stop.Token)
                    do! stream.WriteAsync(body, 0, body.Length, stop.Token)
                    do! stream.FlushAsync(stop.Token)
            with
            | :? IOException
            | :? SocketException
            | :? OperationCanceledException
            | :? ObjectDisposedException -> ()
        }

    let accept () =
        task {
            try
                while not stop.IsCancellationRequested do
                    let! client = listener.AcceptTcpClientAsync(stop.Token)
                    Task.Run(fun () -> serve client :> Task) |> ignore
            with
            | :? OperationCanceledException
            | :? ObjectDisposedException
            | :? SocketException -> ()
        }

    do
        listener.Start()
        Task.Run(fun () -> accept () :> Task) |> ignore

    member _.Url = $"http://127.0.0.1:{(listener.LocalEndpoint :?> IPEndPoint).Port}"

    /// The requests that came in, in order.
    member _.Seen = lock seen (fun () -> List.ofSeq seen)

    interface IDisposable with
        member _.Dispose() =
            stop.Cancel()
            listener.Stop()
            stop.Dispose()
