using Atelier.Import;
using Newtonsoft.Json.Linq;

static void Check(bool pass, string message)
{
    if (!pass) throw new InvalidDataException(message);
}

string source = Path.GetFullPath(args.Single());
var snapshot = AtlasSnapshot.Capture(source);
var restored = AtlasSnapshot.Decode(snapshot.Encode());
var plan = AtlasPlan.Parse(restored.Index);
Check(plan.Frames.Count == 5 && plan.Pages.Count == 2, "Expected the two-page finch and star fixture");
Check(restored.Pages.Zip(snapshot.Pages).All(p => p.First.SequenceEqual(p.Second)), "Changed page content");
Check(plan.Frames[0].Page != plan.Frames[1].Page, "Expected a page change");
Check(plan.Frames[0].DestinationY == 1 && plan.Frames[2].DestinationY == 3, "Trim offsets");
Check(plan.Frames[3].Width == 1 && plan.Frames[3].Height == 1, "Blank frame");
int[] Order(string name) => plan.Clips.Single(c => c.Name == name).Order;
Check(Order("finch__glide").SequenceEqual(new[] { 0, 1, 2, 1 }), "Ping-pong order");
Check(Order("finch__glide").Sum(i => plan.Frames[i].Milliseconds) == 420, "Loop duration");
Check(Order("finch__rewind").SequenceEqual(new[] { 2, 1, 0 }), "Reverse order");
Check(Order("finch__hover").SequenceEqual(new[] { 1 }), "Hold order");
Check(Order("star").SequenceEqual(new[] { 4 }), "Untagged fallback");

Check(plan.Frames[4].Milliseconds == 1, "Minimum atlas hold");

var changed = JObject.Parse(restored.Index);
void ExpectInvalid(string field)
{
    try
    {
        AtlasPlan.Parse(changed.ToString());
        throw new Exception("Expected rejection of " + field);
    }
    catch (InvalidDataException) { }
}
var frame = changed["sprites"]["finch"]["frames"][0];
foreach (long ms in new long[] { 2147483648, uint.MaxValue })
{
    frame["duration_ms"] = ms;
    Check(AtlasPlan.Parse(changed.ToString()).Frames[0].Milliseconds == ms, "Long frame");
}
foreach (long ms in new long[] { 0, 4294967296 })
{
    frame["duration_ms"] = ms;
    ExpectInvalid("out-of-range duration");
}
frame["duration_ms"] = 100;
frame["page"] = 9;
ExpectInvalid("absent page");
Console.WriteLine("Unity snapshot, placement, timing and clip order passed");
