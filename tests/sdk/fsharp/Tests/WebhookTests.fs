/// The Standard Webhooks verifier of the petstore SDK, generated with `webhooks = true`.
module WebhookTests

open System
open System.Net.Http
open System.Text
open Xunit
open Petstore

let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"
let payload = """{"test": 2432232314}"""

let headers (prefix: string) (signature: string) (timestamp: DateTimeOffset) =
    [ $"{prefix}-id", "msg_1"
      $"{prefix}-signature", signature
      $"{prefix}-timestamp", string (timestamp.ToUnixTimeSeconds()) ]

let request (pairs: (string * string) list) =
    let message = new HttpRequestMessage()

    for name, value in pairs do
        message.Headers.TryAddWithoutValidation(name, value) |> ignore

    message

[<Fact>]
let ``Signs like the Standard Webhooks test vector`` () =
    let signature =
        Webhook(secret).Sign("msg_p5jXN8AQM9LWM0D4loKWxJek", DateTimeOffset.FromUnixTimeSeconds 1614265330L, payload)

    Assert.Equal("v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=", signature)

[<Fact>]
let ``Verifies both header families and header containers`` () =
    let webhook = Webhook(secret)
    let now = DateTimeOffset.UtcNow
    let signature = webhook.Sign("msg_1", now, payload)

    for prefix in [ "webhook"; "svix"; "Webhook" ] do
        let pairs = headers prefix signature now
        Assert.Equal(Ok(), webhook.Verify(payload, pairs))

        let lookup (name: string) =
            pairs
            |> List.tryFind (fun (k, _) -> String.Equals(k, name, StringComparison.OrdinalIgnoreCase))
            |> Option.map snd

        Assert.Equal(Ok(), webhook.Verify(Encoding.UTF8.GetBytes payload, lookup))
        use message = request pairs
        Assert.Equal(Ok(), webhook.Verify(payload, message.Headers))

    // A rotated secret: one of several signatures, of several versions, matches.
    use rotated = request (headers "webhook" "v1,AAAA" now)

    rotated.Headers.TryAddWithoutValidation("webhook-signature", $"v2,{signature.Substring 3} {signature}")
    |> ignore

    Assert.Equal(Ok(), webhook.Verify(payload, rotated.Headers))

[<Fact>]
let ``Rejects tampered, stale and incomplete requests`` () =
    let webhook = Webhook(secret)
    let now = DateTimeOffset.UtcNow
    let signature = webhook.Sign("msg_1", now, payload)
    let signed (at: DateTimeOffset) = headers "webhook" (webhook.Sign("msg_1", at, payload)) at

    Assert.Equal(Error WebhookError.NoMatchingSignature, webhook.Verify("tampered", headers "webhook" signature now))
    Assert.Equal(Error WebhookError.MissingHeaders, webhook.Verify(payload, ([]: (string * string) list)))

    let invalid =
        headers "webhook" signature now
        |> List.map (fun (k, v) -> if k = "webhook-timestamp" then k, "soon" else k, v)

    Assert.Equal(Error(WebhookError.InvalidTimestamp "soon"), webhook.Verify(payload, invalid))
    Assert.Equal(Error WebhookError.TimestampTooOld, webhook.Verify(payload, signed (now.AddHours -1.0)))
    Assert.Equal(Error WebhookError.TimestampTooNew, webhook.Verify(payload, signed (now.AddHours 1.0)))
    Assert.Contains("too old", WebhookError.TimestampTooOld.Message)

[<Fact>]
let ``Webhook headers win over Svix headers`` () =
    let webhook = Webhook(secret)
    let now = DateTimeOffset.UtcNow
    let svix = headers "svix" (webhook.Sign("msg_1", now, payload)) now
    let mixed = svix @ headers "webhook" "v1,AAAA" now
    Assert.Equal(Error WebhookError.NoMatchingSignature, webhook.Verify(payload, mixed))

[<Fact>]
let ``Rejects unusable secrets`` () =
    Assert.Throws<ArgumentException>(fun () -> Webhook("whsec_!!!") |> ignore) |> ignore
    Assert.Throws<ArgumentException>(fun () -> Webhook("whsec_") |> ignore) |> ignore
    Assert.Throws<ArgumentException>(fun () -> Webhook(Array.empty<byte>) |> ignore) |> ignore
