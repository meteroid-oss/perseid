/// The multipart `_stream` twin, on the SDK generated from tests/sdk/csharp/_twins/openapi.yaml.
module TwinsTests

open System
open System.Collections.Generic
open System.IO
open System.Net
open System.Net.Http
open System.Text
open System.Text.RegularExpressions
open FSharp.Control
open Xunit
open Audio
open Audio.Api

/// Answers with server-sent events when the request asks for them, else with JSON.
type Server() =
    inherit HttpMessageHandler()

    member val Bodies = List<string>()
    member val Accepts = List<string>()

    override this.SendAsync(request, _) =
        task {
            let! body = request.Content.ReadAsStringAsync()
            this.Bodies.Add body
            let accept = request.Headers.Accept.ToString()
            this.Accepts.Add accept

            return
                if accept = "text/event-stream" then
                    new HttpResponseMessage(
                        HttpStatusCode.OK,
                        Content = new StringContent("data: {\"text\":\"hi\"}\n\n", Encoding.UTF8, "text/event-stream")
                    )
                else
                    new HttpResponseMessage(
                        HttpStatusCode.OK,
                        Content = new StringContent("""{"text":"hi"}""", Encoding.UTF8, "application/json")
                    )
        }

let client (server: Server) =
    new AudioClient(
        { AudioClientOptions.Default with
            Token = Some "key"
            HttpClient = Some(new HttpClient(server)) }
    )

let ok (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got %A{error}"

/// The headers of the part named `name`.
let part (body: string) (name: string) =
    body.Split("\r\n\r\n") |> Array.find (fun headers -> headers.Contains $"name=\"{name}\"" || headers.Contains $"name={name}")

[<Fact>]
let ``Only the stream twin sends stream`` () =
    task {
        let server = new Server()
        use client = client server

        let! plain =
            client.Audio.CreateTranscription(
                { File = Upload.FromBytes [| 1uy |]
                  Language = None }
                : AudioCreateTranscriptionBody
            )

        ok plain |> ignore

        let! streamed =
            client.Audio.CreateTranscriptionStream(
                { File = Upload.FromBytes [| 1uy |]
                  Language = None }
                : AudioCreateTranscriptionStreamBody
            )

        use stream = ok streamed
        let! deltas = TaskSeq.toListAsync stream
        Assert.Equal<string list>([ "hi" ], deltas |> List.map (fun delta -> (ok delta).Text))
        Assert.DoesNotContain("name=stream", server.Bodies[0].Replace("\"", ""))
        Assert.Matches(Regex("name=\"?stream\"?\r\n(.+\r\n)*\r\ntrue\r\n"), server.Bodies[1])
    }

[<Fact>]
let ``A part is typed by the spec unless octet-stream, then by the extension`` () =
    task {
        let server = new Server()
        use client = client server
        let path = Path.Combine(Path.GetTempPath(), $"{Guid.NewGuid():N}.json")
        File.WriteAllText(path, "{}")

        try
            let! first =
                client.Audio.CreateUpload(
                    { Image = Upload.FromFile path
                      Doc = Some(Upload.FromFile path) }
                )

            ok first |> ignore

            let! second =
                client.Audio.CreateUpload(
                    { Image = Upload.FromFile(path, "text/csv")
                      Doc = Some(Upload.FromBytes([| 1uy |], "a.bin")) }
                )

            ok second |> ignore
        finally
            File.Delete path

        Assert.Contains("Content-Type: image/png", part server.Bodies[0] "image")
        Assert.Contains("Content-Type: application/json", part server.Bodies[0] "doc")
        Assert.Contains("Content-Type: text/csv", part server.Bodies[1] "image")
        Assert.Contains("Content-Type: application/octet-stream", part server.Bodies[1] "doc")
    }
