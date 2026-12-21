/// Decoding and encoding of unions sharing a JSON type, best-match object unions, union bodies and
/// open enums, on the SDK generated from tests/fixtures/edge-unions.yaml.
module UnionsTests

open System
open System.Net
open System.Net.Http
open System.Text
open System.Text.Json.Nodes
open System.Threading.Tasks
open Xunit
open UnionsSdk
open UnionsSdk.Models

let private completed =
    """{"id":"c","model":"alpha-1","created_at":"2024-01-02T03:04:05Z","choices":[]"""

let private decode extra =
    Json.deserialize<Completion> (completed + extra + "}")

let private assertJson (expected: string) (actual: string) =
    Assert.True(JsonNode.DeepEquals(JsonNode.Parse expected, JsonNode.Parse actual), $"expected {expected}, got {actual}")

let private ok (result: Result<'T, ApiError>) =
    match result with
    | Ok value -> value
    | Error error -> failwith $"expected a value, got %A{error}"

/// Answers every call with `Reply`, keeps the request bodies, and plays the token endpoint.
type private Server() =
    inherit HttpMessageHandler()

    member val Reply = "{}" with get, set
    member val Bodies = ResizeArray<string>()

    override this.SendAsync(request, cancellationToken) =
        task {
            let! body =
                if isNull request.Content then
                    Task.FromResult ""
                else
                    request.Content.ReadAsStringAsync()

            let respond (text: string) =
                new HttpResponseMessage(HttpStatusCode.OK, Content = new StringContent(text, Encoding.UTF8, "application/json"))

            if request.RequestUri.AbsolutePath.EndsWith("/oauth/token", StringComparison.Ordinal) then
                return respond """{"access_token":"at","token_type":"Bearer","expires_in":3600}"""
            else
                lock this.Bodies (fun () -> this.Bodies.Add body)
                return respond this.Reply
        }

let private client (server: Server) =
    new UnionsSdkClient(
        { UnionsSdkClientOptions.Default with
            BaseUrl = Some "https://unions.test/v1"
            ClientId = Some "id"
            ClientSecret = Some "secret"
            MaxRetries = 0
            HttpClient = Some(new HttpClient(server)) }
    )

[<Fact>]
let ``Prompts pick the variant of their JSON value`` () =
    Assert.Equal(Some(CompletionPrompt.String "hi"), (decode ",\"prompt\":\"hi\"").Prompt)
    Assert.Equal(Some(CompletionPrompt.ArrayOfStrings [ "a"; "b" ]), (decode ",\"prompt\":[\"a\",\"b\"]").Prompt)
    Assert.Equal(Some(CompletionPrompt.ArrayOfIntegers [ 1L; 2L ]), (decode ",\"prompt\":[1,2]").Prompt)

    Assert.Equal(
        Some(CompletionPrompt.ArrayOfIntegerArrays [ [ 1L ]; [ 2L; 3L ] ]),
        (decode ",\"prompt\":[[1],[2,3]]").Prompt
    )

[<Fact>]
let ``An empty array is the first array variant`` () =
    Assert.Equal(Some(CompletionPrompt.ArrayOfStrings []), (decode ",\"prompt\":[]").Prompt)

[<Fact>]
let ``Values no variant fits are kept as received`` () =
    let completion = decode ",\"prompt\":[true]"

    match completion.Prompt with
    | Some(CompletionPrompt.Unrecognized raw) -> Assert.Equal("[true]", raw.Element.GetRawText())
    | other -> failwith $"expected Unrecognized, got %A{other}"

    // System.Text.Json writes the UTC offset of a DateTimeOffset as +00:00, not Z.
    assertJson (completed.Replace("05Z", "05+00:00") + ",\"prompt\":[true]}") (Json.serialize completion)

[<Fact>]
let ``A date-time falls back to a string`` () =
    Assert.Equal(CompletionCreatedAt.DateTime(DateTimeOffset(2024, 1, 2, 3, 4, 5, TimeSpan.Zero)), (decode "").CreatedAt)

    let later =
        Json.deserialize<Completion> """{"id":"c","model":"alpha-1","created_at":"yesterday","choices":[]}"""

    Assert.Equal(CompletionCreatedAt.String "yesterday", later.CreatedAt)

[<Fact>]
let ``Open enums keep unknown values`` () =
    Assert.Equal(ModelIds.Alpha1, (decode "").Model)

    let unknown =
        Json.deserialize<Completion>
            """{"id":"c","model":"gamma-9","created_at":"2024-01-02T03:04:05Z","choices":[]}"""

    Assert.Equal(ModelIds.Other "gamma-9", unknown.Model)
    Assert.Contains("\"model\":\"gamma-9\"", Json.serialize unknown)

[<Fact>]
let ``One field no SDK can type does not untype its model`` () =
    let model = Json.deserialize<Untypable> """{"name":"n","mixed":"auto","count":2}"""
    Assert.Equal("n", model.Name)
    Assert.Equal(Some 2L, model.Count)
    Assert.Equal("auto", model.Mixed.Value.Element.GetString())

[<Fact>]
let ``A required-only anyOf leaves the model a record`` () =
    let image = Json.deserialize<ImageRef> """{"image_url":"u"}"""
    Assert.Equal(Some "u", image.ImageUrl)
    Assert.Equal(None, image.FileId)

[<Fact>]
let ``Requests encode the variant the caller picked`` () =
    task {
        let server = new Server(Reply = completed + "}")
        use client = client server

        let! first =
            client.Completions.Create
                { CreateCompletionRequest.Create(ModelIds.Alpha1, CreateCompletionRequestPrompt.ArrayOfIntegerArrays [ [ 1L ]; [ 2L; 3L ] ]) with
                    Stop = Some(CreateCompletionRequestStop.ArrayOfStrings [ "x"; "y" ])
                    Weight = Some 1.5
                    Timeout = Skippable.Include(Some(CreateCompletionRequestTimeout.Integer 30L)) }

        ok first |> ignore

        let! second =
            client.Completions.Create(CreateCompletionRequest.Create(ModelIds.Alpha1, CreateCompletionRequestPrompt.String "hi"))

        ok second |> ignore
        Assert.Equal(2, server.Bodies.Count)

        assertJson
            """{"model":"alpha-1","prompt":[[1],[2,3]],"stop":["x","y"],"weight":1.5,"timeout":30}"""
            server.Bodies[0]

        assertJson """{"model":"alpha-1","prompt":"hi"}""" server.Bodies[1]
    }

[<Fact>]
let ``Objects without a discriminator are decoded by best match`` () =
    let read (choice: string) =
        (Json.deserialize<Response> ("""{"id":"r","model":"alpha-1","tool_choice":""" + choice + "}"))
            .ToolChoice

    Assert.Equal(Some(ResponseToolChoice.ToolChoiceEnum ToolChoiceEnum.Auto), read "\"auto\"")

    match read """{"name":"f","arguments":"{}"}""" with
    | Some(ResponseToolChoice.FunctionTool tool) -> Assert.Equal("f", tool.Name)
    | other -> failwith $"expected FunctionTool, got %A{other}"

    match read """{"mode":"auto","tools":[]}""" with
    | Some(ResponseToolChoice.AllowedTools tools) -> Assert.Equal(AllowedToolsMode.Auto, tools.Mode)
    | other -> failwith $"expected AllowedTools, got %A{other}"

    match read """{"type":"web_search"}""" with
    | Some(ResponseToolChoice.HostedTool tool) -> Assert.Equal(HostedToolType.WebSearch, tool.Type)
    | other -> failwith $"expected HostedTool, got %A{other}"

    match read """{"nothing":"fits"}""" with
    | Some(ResponseToolChoice.Unrecognized _) -> ()
    | other -> failwith $"expected Unrecognized, got %A{other}"

[<Fact>]
let ``Object variants encode as their model`` () =
    let response =
        { Response.Create("r", ModelIds.Alpha1) with
            ToolChoice = Some(ResponseToolChoice.FunctionTool(FunctionTool.Create "f")) }

    assertJson """{"id":"r","model":"alpha-1","tool_choice":{"name":"f"}}""" (Json.serialize response)

[<Fact>]
let ``Union response bodies are typed`` () =
    task {
        let server = new Server(Reply = """{"text":"t"}""")
        use client = client server
        let request = CreateTranscriptionRequest.Create("f", ModelIds.Alpha1)
        let! plain = client.Transcriptions.Create request

        match ok plain with
        | CreateTranscriptionResponse.Transcription value -> Assert.Equal("t", value.Text)
        | other -> failwith $"expected Transcription, got %A{other}"

        server.Reply <- """{"text":"t","duration":1.5,"language":"en"}"""
        let! verbose = client.Transcriptions.Create request

        match ok verbose with
        | CreateTranscriptionResponse.TranscriptionVerbose value -> Assert.Equal("en", value.Language)
        | other -> failwith $"expected TranscriptionVerbose, got %A{other}"
    }

[<Fact>]
let ``Named union bodies are typed in lists`` () =
    task {
        let server =
            new Server(Reply = """[{"text":"a"},{"text":"b","duration":1,"language":"en"}]""")

        use client = client server
        let! results = client.Transcriptions.List()

        match ok results with
        | [ TranscriptionResult.Transcription _; TranscriptionResult.TranscriptionVerbose _ ] -> ()
        | other -> failwith $"expected a Transcription then a TranscriptionVerbose, got %A{other}"
    }

[<Fact>]
let ``Union request bodies take their variants`` () =
    task {
        let server = new Server(Reply = """{"id":"g"}""")
        use client = client server
        let! byText = client.Grades.Create(CreateGradeRequest.GradeByText(GradeByText.Create "t"))
        ok byText |> ignore
        let! byScore = client.Grades.Create(CreateGradeRequest.GradeByScore(GradeByScore.Create 0.5))
        ok byScore |> ignore
        Assert.Equal(2, server.Bodies.Count)
        assertJson """{"text":"t"}""" server.Bodies[0]
        assertJson """{"score":0.5}""" server.Bodies[1]
    }
