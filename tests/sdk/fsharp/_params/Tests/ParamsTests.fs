/// How parameters and forms are encoded, where paging starts and what failures become, on the SDK
/// of tests/sdk/fsharp/_params/openapi.yaml.
module ParamsTests

open System
open System.IO
open System.Net
open System.Net.Http
open System.Threading
open System.Threading.Tasks
open FSharp.Control
open Xunit
open Params
open Params.Models

[<Sealed>]
type Server(respond: int -> HttpResponseMessage) =
    inherit HttpMessageHandler()
    let seen = ResizeArray<string * HttpRequestMessage>()
    /// The decoded path and query of each request, then its decoded body.
    member _.Seen = seen |> Seq.map fst |> List.ofSeq
    member _.Requests = seen |> Seq.map snd |> List.ofSeq

    override _.SendAsync(request, cancellationToken) =
        task {
            let! body =
                if isNull request.Content then
                    Task.FromResult ""
                else
                    request.Content.ReadAsStringAsync cancellationToken

            let target = Uri.UnescapeDataString request.RequestUri.PathAndQuery
            seen.Add((target + (if body = "" then "" else " " + Uri.UnescapeDataString body), request))
            return respond seen.Count
        }

/// A body that arrives as `read` gives it.
type Arriving(read: CancellationToken -> Task) =
    inherit MemoryStream()
    override _.CopyToAsync(_, _, cancellationToken) = read cancellationToken

let options =
    { ParamsClientOptions.Default with
        BaseUrl = Some "https://params.test"
        Token = Some "token"
        MaxRetries = 0 }

let connect options respond =
    let server = new Server(respond)
    new ParamsClient({ options with HttpClient = Some(new HttpClient(server)) }), server

let json (text: string) =
    new HttpResponseMessage(HttpStatusCode.OK, Content = new StringContent(text))

let empty _ =
    new HttpResponseMessage(HttpStatusCode.NoContent)

let page more _ =
    json $"""{{"data":[{{"id":"a"}},{{"id":"b"}}],"total_pages":4,"total":8,"has_more":{more}}}"""

let nested =
    { Nested.Create() with
        Name = Some "n"
        Address = Some { NestedAddress.Create() with City = Some "P" }
        Tags = Some [ "x"; "y" ]
        Lines = Some [ Item.Create "i1" ] }

/// The items of a paginated operation, bounded so that a paging loop fails instead of hanging.
let take items =
    items |> TaskSeq.truncate 20 |> TaskSeq.toListAsync

[<Fact>]
let ``Page numbers go on from the page asked for`` () =
    task {
        let client, server = connect options (page "true")
        use _ = client
        let! items = take (client.Paged.ListAll(page = 3L))
        Assert.Equal<string list>([ "/paged?page=3"; "/paged?page=4" ], server.Seen)
        Assert.Equal(4, items.Length)
    }

[<Fact>]
let ``Offsets go on from the offset asked for`` () =
    task {
        let client, server = connect options (page "true")
        use _ = client
        let! items = take (client.Offset.ListAll(offset = 4L, limit = 2L))
        Assert.Equal<string list>([ "/offset?offset=4&limit=2"; "/offset?offset=6&limit=2" ], server.Seen)
        Assert.Equal(4, items.Length)
    }

[<Fact>]
let ``Paging backwards moves the cursor it started from`` () =
    task {
        let client, server = connect options (fun n -> page (if n < 2 then "true" else "false") n)
        use _ = client
        let! _ = take (client.Cursor.ListAll(endingBefore = "z"))
        Assert.Equal<string list>([ "/cursor?ending_before=z"; "/cursor?ending_before=a" ], server.Seen)
    }

[<Fact>]
let ``A cursor that does not move ends the pages`` () =
    task {
        let client, server = connect options (page "true")
        use _ = client
        let! _ = take (client.Cursor.ListAll())
        Assert.Equal<string list>([ "/cursor"; "/cursor?starting_after=b" ], server.Seen)
    }

[<Fact>]
let ``Path parameters follow their style`` () =
    task {
        let client, server = connect options empty
        use _ = client
        let! _ = client.Label.Retrieve [ "a"; "b/c" ]
        let! _ = client.Matrix.Retrieve "7"
        let! _ = client.Simple.Retrieve [ "a"; "b" ]
        Assert.Equal<string list>([ "/label/.a.b/c"; "/matrix/;id=7"; "/simple/a,b" ], server.Seen)
        Assert.Equal("/label/.a.b%2Fc", server.Requests.Head.RequestUri.AbsolutePath)
    }

[<Fact>]
let ``Query parameters follow their style`` () =
    task {
        let client, server = connect options empty
        use _ = client
        let! _ = client.Query.Retrieve(deep = nested)
        let! _ = client.Query.Retrieve(js = nested)
        let! _ = client.Query.Retrieve(piped = [ "a"; "b" ])

        Assert.Equal<string list>(
            [ "/query?deep[address][city]=P&deep[lines][0][id]=i1&deep[name]=n&deep[tags][]=x&deep[tags][]=y"
              """/query?js={"address":{"city":"P"},"lines":[{"id":"i1"}],"name":"n","tags":["x","y"]}"""
              "/query?piped=a|b" ],
            server.Seen
        )
    }

[<Fact>]
let ``A JSON header is sent as JSON`` () =
    task {
        let client, server = connect options empty
        use _ = client
        let! _ = client.Query.Retrieve(xIds = [ 1L; 2L ])
        Assert.Equal<string seq>([ "[1,2]" ], server.Requests.Head.Headers.GetValues "X-Ids")
    }

[<Fact>]
let ``Forms nest objects and follow the encoding of their fields`` () =
    task {
        let client, server = connect options empty
        use _ = client
        let! _ = client.Form.Create nested

        let! _ =
            client.EncodedForm.Create
                { Codes.Create() with
                    Deep = Some [ "a"; "b" ]
                    Csv = Some [ "c"; "d" ] }

        Assert.Equal<string list>(
            [ "/form address[city]=P&lines[0][id]=i1&name=n&tags=x&tags=y"
              "/encoded-form csv=c,d&deep[]=a&deep[]=b" ],
            server.Seen
        )
    }

[<Fact>]
let ``Client headers replace those the client sets`` () =
    task {
        let options =
            { options with Headers = [ "authorization", "Bearer mine"; "User-Agent", "mine/1" ] }

        let client, server = connect options empty
        use _ = client
        let! _ = client.Matrix.Retrieve "7"
        let headers = server.Requests.Head.Headers
        Assert.Equal<string seq>([ "Bearer mine" ], headers.GetValues "Authorization")
        Assert.Equal("mine/1", headers.UserAgent.ToString())
    }

[<Fact>]
let ``An invalid decimal is a decoding error`` () =
    task {
        let client, _ = connect options (fun _ -> json """{"id":"a","amount":"n/a"}""")
        use _ = client

        match! client.ItemApi.Retrieve() with
        | Error(Decode _) -> ()
        | other -> failwith $"expected a Decode error, got %A{other}"
    }

let errorBody read _ =
    new HttpResponseMessage(HttpStatusCode.BadRequest, Content = new StreamContent(new Arriving(read)))

[<Fact>]
let ``An error body cut short is a network error`` () =
    task {
        let client, _ = connect options (errorBody (fun _ -> Task.FromException(IOException "reset")))
        use _ = client

        match! client.Bin.Retrieve() with
        | Error(Network _) -> ()
        | other -> failwith $"expected a Network error, got %A{other}"
    }

[<Fact>]
let ``An error body that stalls times out`` () =
    task {
        let stall (cancellationToken: CancellationToken) =
            Task.Delay(TimeSpan.FromSeconds 30.0, cancellationToken)

        let options = { options with Timeout = TimeSpan.FromMilliseconds 200.0 }
        let client, _ = connect options (errorBody stall)
        use _ = client

        match! client.Bin.Retrieve() with
        | Error Timeout -> ()
        | other -> failwith $"expected a Timeout, got %A{other}"
    }
