/// Binary responses read as they arrive, against an in-process handler.
module BinaryTests

open System
open System.IO
open System.Net
open System.Net.Http
open System.Net.Http.Headers
open System.Text
open System.Threading
open System.Threading.Tasks
open Xunit
open Torture
open HttpSupport

/// A body of `parts`, each after `pause` but the first, failing past them when `truncated`.
type private Parts(pause: CancellationToken -> Task, truncated: bool, parts: string[]) =
    inherit Stream()

    let mutable next = 0
    let mutable current: byte[] = [||]
    let mutable offset = 0

    override _.CanRead = true
    override _.CanSeek = false
    override _.CanWrite = false
    override _.Length = raise (NotSupportedException())

    override _.Position
        with get () = raise (NotSupportedException())
        and set _ = raise (NotSupportedException())

    override _.ReadAsync(buffer: Memory<byte>, cancellationToken: CancellationToken) : ValueTask<int> =
        ValueTask<int>(
            task {
                if offset = current.Length then
                    if next = parts.Length then
                        if truncated then
                            raise (IOException "the connection was reset")
                    else
                        if next > 0 then
                            do! pause cancellationToken

                        current <- Encoding.UTF8.GetBytes parts[next]
                        next <- next + 1
                        offset <- 0

                let count = min buffer.Length (current.Length - offset)
                current.AsMemory(offset, count).CopyTo buffer
                offset <- offset + count
                return count
            }
        )

    override this.ReadAsync(buffer: byte[], offset: int, count: int, cancellationToken: CancellationToken) =
        this.ReadAsync(buffer.AsMemory(offset, count), cancellationToken).AsTask()

    override this.Read(buffer: byte[], offset: int, count: int) =
        this.ReadAsync(buffer, offset, count, CancellationToken.None).GetAwaiter().GetResult()

    override _.Flush() = ()
    override _.Seek(_, _) = raise (NotSupportedException())
    override _.SetLength _ = raise (NotSupportedException())
    override _.Write(_, _, _) = raise (NotSupportedException())

/// A PDF response of `body`, with a header of its own.
let private pdf (body: Stream) =
    let content = new StreamContent(body)
    content.Headers.ContentType <- MediaTypeHeaderValue("application/pdf")
    let response = new HttpResponseMessage(HttpStatusCode.OK, Content = content)
    response.Headers.Add("Content-Disposition-Hint", "t1.pdf")
    response

let private parts pause truncated (texts: string list) =
    pdf (new Parts(pause, truncated, Array.ofList texts))

let private now: CancellationToken -> Task = fun _ -> Task.CompletedTask

let private delay (milliseconds: int) : CancellationToken -> Task =
    fun token -> Task.Delay(milliseconds, token)

let private text (result: Result<byte[], ApiError>) = Encoding.UTF8.GetString(ok result)

[<Fact>]
let ``The body streams before it ends`` () =
    task {
        let gate = TaskCompletionSource()
        let client, _ = client (fun _ -> parts (fun token -> gate.Task.WaitAsync token) false [ "%PDF-"; "rest" ])
        use _ = client
        let! download = client.Things.Download "t1"
        use body = ok download
        Assert.Equal(Some "application/pdf", body.ContentType)
        Assert.Equal<string list>([ "t1.pdf" ], body.Headers["content-disposition-hint"])
        let! stream = body.OpenStream()
        let first = Array.zeroCreate<byte> 5
        do! stream.ReadExactlyAsync(first.AsMemory())
        Assert.Equal("%PDF-", Encoding.UTF8.GetString first)
        gate.SetResult()
        let! rest = body.ReadAsBytes()
        Assert.Equal("rest", text rest)
    }

[<Fact>]
let ``The body is read whole, copied or written to a file`` () =
    task {
        let client, _ = client (fun _ -> parts now false [ "%PDF-"; "1.7" ])
        use _ = client
        let! whole = client.Things.Download "t1"
        use whole = ok whole
        let! bytes = whole.ReadAsBytes()
        Assert.Equal("%PDF-1.7", text bytes)

        let path = Path.GetTempFileName()

        try
            let! download = client.Things.Download "t1"
            use body = ok download
            let! written = body.WriteToFile path
            ok written
            Assert.Equal("%PDF-1.7", File.ReadAllText path)
        finally
            File.Delete path

        let! download = client.Things.Download "t1"
        use body = ok download
        let! stream = body.OpenStream()
        use copy = new MemoryStream()
        do! stream.CopyToAsync copy
        Assert.Equal("%PDF-1.7", Encoding.UTF8.GetString(copy.ToArray()))
    }

[<Fact>]
let ``A failed download leaves the file as it was`` () =
    task {
        let client, _ = client (fun n -> parts now (n = 1) [ "%PDF-"; "1.7" ])
        use _ = client
        let dir = Directory.CreateTempSubdirectory()

        try
            let path = Path.Combine(dir.FullName, "t1.pdf")
            File.WriteAllText(path, "old")
            let! failing = client.Things.Download "t1"
            use failing = ok failing
            let! failure = failing.WriteToFile path

            match failure with
            | Error(Network _) -> ()
            | other -> failwith $"expected a network error, got %A{other}"

            Assert.Equal("old", File.ReadAllText path)
            let! download = client.Things.Download "t1"
            use body = ok download
            let! written = body.WriteToFile path
            ok written
            Assert.Equal("%PDF-1.7", File.ReadAllText path)
            Assert.Equal<string[]>([| path |], Directory.GetFiles dir.FullName)
        finally
            dir.Delete(true)
    }

[<Fact>]
let ``An error status is an error before the body`` () =
    task {
        let client, server =
            client (fun _ ->
                new HttpResponseMessage(
                    HttpStatusCode.NotFound,
                    Content = new StringContent("""{"message":"no such thing"}""", Encoding.UTF8, "application/json")
                ))

        use _ = client
        let! result = client.Things.Download "t1"

        match failed result with
        | NotFound e as error ->
            Assert.Contains("no such thing", e.Body)
            Assert.Contains("no such thing", error.Message)
        | other -> failwith $"expected NotFound, got {other}"

        Assert.Equal(1, server.Count)
    }

[<Fact>]
let ``Retries stop once the headers arrive`` () =
    task {
        let client, server =
            client (fun n ->
                if n = 1 then
                    new HttpResponseMessage(HttpStatusCode.ServiceUnavailable)
                else
                    parts now true [ "%PDF-" ])

        use _ = client
        let! download = client.Things.Download "t1"
        use body = ok download
        Assert.Equal(2, server.Count)
        let! bytes = body.ReadAsBytes()

        match bytes with
        | Error(Network _) -> ()
        | other -> failwith $"expected a network error, got %A{other}"

        Assert.Equal(2, server.Count)
    }

[<Fact>]
let ``The timeout bounds the headers, not the download`` () =
    task {
        let client, _ =
            clientWith
                { options with Timeout = TimeSpan.FromMilliseconds 200.0 }
                (fun _ -> parts (delay 300) false [ "x"; "x"; "x" ])

        use _ = client
        let! download = client.Things.Download "t1"
        use body = ok download
        let! bytes = body.ReadAsBytes()
        Assert.Equal(3, (ok bytes).Length)
    }

[<Fact>]
let ``The token of a read cancels it`` () =
    task {
        let client, _ = client (fun _ -> parts (delay 5000) false [ "%PDF-"; "never" ])
        use _ = client
        let! download = client.Things.Download "t1"
        use body = ok download
        use cancel = new CancellationTokenSource()
        cancel.CancelAfter 50

        let! thrown =
            task {
                try
                    let! _ = body.ReadAsBytes cancel.Token
                    return false
                with :? OperationCanceledException ->
                    return true
            }

        Assert.True(thrown, "a cancelled read throws OperationCanceledException")
    }
