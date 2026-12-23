/// Union variants sharing a tag, on the SDK generated from tests/sdk/rust/tags/openapi.yaml.
module TagsTests

open System.Text.Json
open System.Text.Json.Nodes
open Xunit
open Tags
open Tags.Models

let decode (json: string) = Json.deserialize<Turn> json

[<Fact>]
let ``Variants sharing a tag are sent with it, once`` () =
    let turns =
        [ Turn.Message(SimpleTurn.Create "hi")
          Turn.UserTurn(UserTurn.Create([ "a" ], "user"))
          Turn.AssistantTurn(AssistantTurn.Create("m1", [], "message")) ]

    for turn in turns do
        let text = Json.serialize turn
        Assert.Equal("message", JsonNode.Parse(text).["type"].GetValue<string>())
        Assert.Equal(2, text.Split("\"type\"").Length)

[<Fact>]
let ``A shared tag decodes as the variant knowing the data`` () =
    match decode """{"type": "message", "content": "hi"}""" with
    | Turn.Message turn -> Assert.Equal("hi", turn.Content)
    | other -> failwith $"expected Message, got %A{other}"

    match decode """{"type": "message", "role": "user", "parts": ["a"]}""" with
    | Turn.UserTurn user -> Assert.Equal<string list>([ "a" ], user.Parts)
    | other -> failwith $"expected UserTurn, got %A{other}"

    match decode """{"type": "message", "id": "m1", "parts": []}""" with
    | Turn.AssistantTurn assistant -> Assert.Equal("m1", assistant.Id)
    | other -> failwith $"expected AssistantTurn, got %A{other}"

    let error = Assert.ThrowsAny<JsonException>(fun () -> decode """{"type": "message"}""" |> ignore)
    Assert.Contains("content", error.Message)

[<Fact>]
let ``Shared tags round-trip`` () =
    let json =
        """
        {"turns": [
            {"type": "message", "content": "hi"},
            {"type": "message", "role": "user", "parts": ["a"]},
            {"type": "message", "id": "m1", "parts": []},
            {"type": "tool", "output": "42"}
        ]}
        """

    let conversation = Json.deserialize<Conversation> json
    Assert.True(JsonNode.DeepEquals(JsonNode.Parse json, JsonNode.Parse(Json.serialize conversation)))
