/// Models read and written back: the JSON of the API survives, values are exact.
module RoundTripTests

open System
open System.Globalization
open System.Text.Json
open Xunit
open Torture
open Torture.Models

let private thing =
    """{"id":"t1","name":"n","created_at":"2024-01-02T03:04:05.1234567+02:00","kind":"beta-2",
"count":9007199254740993,"unsigned":18446744073709551615,"nullable_required":null,
"tags":["a"],"metadata":{"k":"v"},"attrs":{"x":[1,2]},"amount":"12.50","birthday":"2024-02-29",
"priority":-1,"nested_map":{"a":[{"line1":"l"}]},"anyof_nullable_ref":{"line1":"x"},"mode":"only"}"""

/// The JSON of `text`, compared by content.
let private jsonOf (text: string) =
    use document = JsonDocument.Parse text
    JsonValue(document.RootElement.Clone())

/// `json` read as a `'T` and written back is `expected`, by default `json` itself.
let private roundTrip<'T> (json: string) (expected: string option) =
    let parsed = Json.deserialize<'T> json
    let written = Json.serialize parsed
    let want = defaultArg expected json
    Assert.True(jsonOf want = jsonOf written, $"{typeof<'T>.Name}: {written}")

[<Fact>]
let ``Payloads survive a round trip`` () =
    roundTrip<Thing> thing None
    roundTrip<Shape> """{"type":"circle","radius":1.5}""" None
    roundTrip<Shape> """{"type":"triangle","a":1,"nested":{"b":[true]}}""" None
    roundTrip<Pet> """{"pet_type":"Cat","meow":true}""" None
    roundTrip<Activity> """{"kind":"opened","at":"2024-01-02T03:04:05+00:00"}""" None
    roundTrip<Activity> """{"kind":"reopened"}""" None
    roundTrip<Activity> """{"kind":"closed","by":"me"}""" None
    roundTrip<InlineEvent> """{"event":"deleted","reason":null}""" None
    roundTrip<Composed> """{"id":"b1","created_at":"2024-01-02T03:04:05+00:00","extra":"e","sibling_prop":"s"}""" None

    roundTrip<TreeNode>
        """{"value":"root","children":[{"value":"c","children":[]}],"next":{"value":"n","children":[]}}"""
        None

    roundTrip<UnionHolder>
        """{"shape":{"type":"circle","radius":1.5},"shapes":[{"type":"square","side":1.5}],
"shape_map":{"k":{"type":"square","side":3.5}},"inline_union":["a",1],"empty":{},
"free_form":{"any":1},"counts":{"a":9007199254740993},"nested":{"id":"n","depth":2}}"""
        None

    roundTrip<Reserved>
        """{"type":"t","class":"c","default":"d","import":"i","null":"n","kebab-case":"k","with space":"w","$dollar":"d","1leading":"l"}"""
        None

    roundTrip<WidgetReactions> """{"+1":3,"-1":1}""" None

[<Fact>]
let ``Optional nulls are dropped but required nulls kept`` () =
    let withNull = thing.Replace("\"mode\":\"only\"", "\"mode\":\"only\",\"nullable_optional\":null")
    roundTrip<Thing> withNull (Some thing)

[<Fact>]
let ``Large integers, decimals and offsets are exact`` () =
    let parsed = Json.deserialize<Thing> thing
    Assert.Equal(9007199254740993L, parsed.Count)
    Assert.Equal(Some UInt64.MaxValue, parsed.Unsigned)
    Assert.Equal(Some 12.50m, parsed.Amount)
    Assert.Equal("12.50", parsed.Amount.Value.ToString(CultureInfo.InvariantCulture))
    Assert.Equal(TimeSpan.FromHours 2.0, parsed.CreatedAt.Offset)
    Assert.Equal(Some(DateTime(2024, 2, 29)), parsed.Birthday)

[<Fact>]
let ``Unknown enum values are kept`` () =
    let parsed =
        Json.deserialize<Thing> (thing.Replace("\"beta-2\"", "\"brand-new\"").Replace("\"priority\":-1", "\"priority\":99"))

    Assert.Equal(Kind.Other "brand-new", parsed.Kind)
    Assert.Equal(Some(LanguagePrimitives.EnumOfValue<int64, Priority> 99L), parsed.Priority)
    Assert.Equal(Kind.Beta2, Json.deserialize<Kind> "\"beta-2\"")
    Assert.Equal(Priority.Negative, Json.deserialize<Priority> "-1")
    Assert.Contains("\"kind\":\"brand-new\"", Json.serialize parsed)
    Assert.Contains("\"priority\":99", Json.serialize parsed)

[<Fact>]
let ``Known enum values are cases to match on`` () =
    let describe kind =
        match kind with
        | Kind.Alpha -> "first"
        | Kind.Beta2 -> "second"
        | _ -> "other"

    Assert.Equal("second", describe Kind.Beta2)
    Assert.Equal("other", describe (Json.deserialize<Kind> "\"brand-new\""))
    Assert.Equal("\"beta-2\"", Json.serialize Kind.Beta2)

[<Fact>]
let ``Unknown variants keep their JSON`` () =
    match Json.deserialize<Shape> """{"type":"triangle","a":1}""" with
    | Shape.Unrecognized raw ->
        Assert.Equal("triangle", raw.Element.GetProperty("type").GetString())
        Assert.Equal(1, raw.Element.GetProperty("a").GetInt32())
    | other -> failwith $"expected an unrecognized shape, got %A{other}"

[<Fact>]
let ``Variants wrap their model and write the tag once`` () =
    let json = Json.serialize (Shape.Circle(Circle.Create(2.5, "circle")))
    Assert.Equal("""{"type":"circle","radius":2.5}""", json)

    match Json.deserialize<Shape> json with
    | Shape.Circle circle -> Assert.Equal(2.5, circle.Radius)
    | other -> failwith $"expected a circle, got %A{other}"

    match Json.deserialize<Activity> """{"kind":"reopened"}""" with
    | Activity.Reopened opened -> Assert.Equal("reopened", opened.Kind)
    | other -> failwith $"expected reopened, got %A{other}"

    // A variant sharing a model with another is written with its own tag.
    Assert.Equal("""{"kind":"reopened"}""", Json.serialize (Activity.Reopened(Opened.Create "reopened")))

[<Fact>]
let ``Records compare collections and unknown properties by value`` () =
    let parsed = Json.deserialize<Thing> thing
    let copy = Json.deserialize<Thing> thing
    Assert.Equal(parsed, copy)
    Assert.Equal(parsed.GetHashCode(), copy.GetHashCode())
    Assert.NotEqual(parsed, { copy with Tags = [ "b" ] })

    let extra = Json.deserialize<Thing> (thing.Replace("\"mode\"", "\"brand_new\":[1],\"mode\""))
    Assert.Equal(1, extra.AdditionalProperties["brand_new"].Element[0].GetInt32())
    Assert.NotEqual(parsed, extra)
    Assert.Contains("\"brand_new\":[1]", Json.serialize extra)

    let holder =
        { UnionHolder.Create(Shape.Circle(Circle.Create(1.0, "circle")), []) with
            InlineUnion = Some(UnionHolderInlineUnion.ArrayOfStrings [ "a" ]) }

    Assert.Equal(
        holder,
        { holder with
            Shapes = []
            InlineUnion = Some(UnionHolderInlineUnion.ArrayOfStrings [ "a" ]) }
    )

[<Fact>]
let ``Patch bodies tell absent from null`` () =
    Assert.Equal("{}", Json.serialize (ThingPatch.Create()))

    Assert.Equal(
        """{"description":null}""",
        Json.serialize
            { ThingPatch.Create() with
                Description = Skippable.Include None }
    )

    Assert.Equal(
        """{"count":3,"name":"n"}""",
        Json.serialize
            { ThingPatch.Create() with
                Count = Skippable.Include(Some 3L)
                Name = Some "n" }
    )

    let cleared = Json.deserialize<ThingPatch> """{"description":null}"""
    Assert.Equal(Skippable.Include None, cleared.Description)
    Assert.Equal(Skippable.Skip, cleared.Count)
    Assert.NotEqual(ThingPatch.Create(), cleared)

[<Fact>]
let ``Primitive or object unions are typed by their JSON value`` () =
    let holder =
        Json.deserialize<UnionHolder>
            """{"shape":{"type":"circle","radius":1},"shapes":[],"str_or_int":7,"inline_union":["a","b"]}"""

    Assert.Equal(Some(UnionHolderStrOrInt.Integer 7L), holder.StrOrInt)
    Assert.Equal(Some(UnionHolderInlineUnion.ArrayOfStrings [ "a"; "b" ]), holder.InlineUnion)

    let changed =
        { holder with
            StrOrInt = Some(UnionHolderStrOrInt.String "seven")
            InlineUnion = Some(UnionHolderInlineUnion.String "one") }

    let json = Json.serialize changed
    Assert.Contains("\"str_or_int\":\"seven\"", json)
    Assert.Contains("\"inline_union\":\"one\"", json)

    let unknown =
        Json.deserialize<UnionHolder>
            """{"shape":{"type":"circle","radius":1},"shapes":[],"str_or_int":{"x":true}}"""

    match unknown.StrOrInt with
    | Some(UnionHolderStrOrInt.Unrecognized raw) -> Assert.True(raw.Element.GetProperty("x").GetBoolean())
    | other -> failwith $"expected an unrecognized value, got %A{other}"

    Assert.Contains("\"str_or_int\":{\"x\":true}", Json.serialize unknown)

/// The variant of an account and its id.
let private describe (account: ObjectUnionsAccount) =
    match account with
    | ObjectUnionsAccount.String id -> "string", Some id
    | ObjectUnionsAccount.Account a -> "account", Some a.Id
    | ObjectUnionsAccount.DeletedAccount d -> "deleted", Some d.Id
    | ObjectUnionsAccount.Unrecognized _ -> "unrecognized", None

[<Theory>]
[<InlineData("\"a0\"", "string", "a0")>]
[<InlineData("""{"id":"a1","object":"account","email":"e"}""", "account", "a1")>]
[<InlineData("""{"deleted":true,"id":"a2","object":"account"}""", "deleted", "a2")>]
[<InlineData("""{"object":"account_v2","id":"a3"}""", "unrecognized", null)>]
let ``Unions of objects pick their variant`` (json: string, variant: string, id: string) =
    let picked, found = describe (Json.deserialize<ObjectUnionsAccount> json)
    Assert.Equal(variant, picked)
    Assert.Equal(Option.ofObj id, found)
    roundTrip<ObjectUnionsAccount> json None

[<Fact>]
let ``Unions of objects decode as another variant and keep unknown shapes`` () =
    match Json.deserialize<ObjectUnionsAccount> """{"deleted":true,"id":"a2","object":"account"}""" with
    | ObjectUnionsAccount.DeletedAccount deleted ->
        Assert.Equal("a2", (Json.deserialize<Account> (Json.serialize deleted)).Id)
    | other -> failwith $"expected a deleted account, got %A{other}"

    let json =
        """{"source":{"file_id":"f"},"sources":[{"url":"u","detail":"d"},{"path":"p"}],
"document":{"title":"t","author":"a"},"loose":{"title":"t"}}"""

    let unions = Json.deserialize<ObjectUnions> json

    match unions.Source, unions.Sources, unions.Document with
    | Some(ObjectUnionsSource.FileSource _),
      Some [ ObjectUnionsSources.UrlSource _; ObjectUnionsSources.Unrecognized _ ],
      Some(ObjectUnionsDocument.Article _) -> ()
    | other -> failwith $"unexpected variants %A{other}"

    roundTrip<ObjectUnions> json None

    match Json.deserialize<ObjectUnionsDocument> """{"title":"t"}""" with
    | ObjectUnionsDocument.Draft _ -> ()
    | other -> failwith $"expected a draft, got %A{other}"

    match Json.deserialize<ObjectUnionsDocument> """{"body":"b"}""" with
    | ObjectUnionsDocument.Unrecognized _ -> ()
    | other -> failwith $"expected an unrecognized document, got %A{other}"
