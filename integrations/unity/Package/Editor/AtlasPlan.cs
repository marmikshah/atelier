using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Newtonsoft.Json;
using Newtonsoft.Json.Linq;

namespace Atelier.Import
{
    // Independent of Unity so the index contract can be tested headlessly.
    public sealed class AtlasPlan
    {
        public sealed class Page
        {
            public string File;
            public int Width, Height;
        }

        public sealed class Frame
        {
            public string Name;
            public int Page, Width, Height, SourceWidth, SourceHeight;
            public int Left, Bottom, DestinationX, DestinationY;
            public long Milliseconds;
        }

        public sealed class Clip
        {
            public string Name;
            public int[] Order;
        }

        public readonly List<Page> Pages = new List<Page>();
        public readonly List<Frame> Frames = new List<Frame>();
        public readonly List<Clip> Clips = new List<Clip>();

        static void Require(bool ok, string field)
        {
            if (!ok) throw new InvalidDataException("Invalid Atelier " + field);
        }

        static long Integer(JToken token, string field, long min, long max)
        {
            Require(token?.Type == JTokenType.Integer, field);
            long n = (long)token;
            Require(n >= min && n <= max, field);
            return n;
        }

        static int Number(JToken token, string field, int min = 0, int max = 8192)
        {
            return (int)Integer(token, field, min, max);
        }

        static int[] Vector(JToken token, string field, int size)
        {
            Require(token is JArray && token.Count() == size, field);
            return token.Select(value => Number(value, field)).ToArray();
        }

        public static AtlasPlan Parse(string source)
        {
            var data = JObject.Parse(source, new JsonLoadSettings {
                DuplicatePropertyNameHandling = DuplicatePropertyNameHandling.Error
            });
            Number(data["version"], "version (expected 1)", 1, 1);
            var plan = new AtlasPlan();
            Require(data["pages"] is JArray && data["sprites"] is JObject, "index");
            long pixels = 0;
            foreach (var item in data["pages"])
            {
                var name = (string)item["file"];
                Require(!string.IsNullOrEmpty(name) && name.EndsWith(".png", StringComparison.OrdinalIgnoreCase)
                    && name.IndexOfAny(new[] { '/', '\\', ':' }) < 0, "page filename");
                var page = new Page { File = name, Width = Number(item["width"], "width", 1),
                    Height = Number(item["height"], "height", 1) };
                pixels += page.Width * page.Height;
                Require(pixels <= 67108864, "page budget");
                plan.Pages.Add(page);
            }
            var names = new HashSet<string>();
            pixels = 0;
            foreach (var pair in ((JObject)data["sprites"]).Properties())
            {
                var sprite = pair.Value;
                string key = pair.Name;
                var size = Vector(sprite["source_size"], key + " canvas", 2);
                Require(key.Length > 0 && sprite["frames"] is JArray && sprite["tags"] is JArray, key);
                int start = plan.Frames.Count;
                foreach (var item in sprite["frames"])
                {
                    int index = Number(item["page"], key + " page", 0, plan.Pages.Count - 1);
                    var page = plan.Pages[index];
                    var r = Vector(item["rect"], key + " rect", 4);
                    var offset = Vector(item["offset"], key + " offset", 2);
                    Require(r[2] > 0 && r[3] > 0 && r[0]+r[2] <= page.Width && r[1]+r[3] <= page.Height, key + " page bounds");
                    Require(offset[0]+r[2] <= size[0] && offset[1]+r[3] <= size[1], key + " canvas bounds");
                    pixels += size[0] * size[1];
                    Require(pixels <= 67108864 && plan.Frames.Count < 16384, "frame budget");
                    plan.Frames.Add(new Frame {
                        Name = key + "_" + (plan.Frames.Count - start), Page = index,
                        SourceWidth = size[0], SourceHeight = size[1], Width = r[2], Height = r[3],
                        Left = r[0], Bottom = page.Height - r[1] - r[3],
                        DestinationX = offset[0], DestinationY = size[1] - offset[1] - r[3],
                        Milliseconds = Integer(item["duration_ms"], "duration", 1, uint.MaxValue)
                    });
                }
                int count = plan.Frames.Count - start;
                Require(count > 0, key + " frames");
                var tags = (JArray)sprite["tags"];
                if (tags.Count == 0)
                {
                    Require(names.Add(key), "duplicate clip " + key);
                    plan.Clips.Add(new Clip { Name = key, Order = Enumerable.Range(start, count).ToArray() });
                }
                foreach (var tag in tags)
                {
                    string name = key + "__" + (string)tag["name"];
                    Require(!string.IsNullOrEmpty((string)tag["name"]) && names.Add(name), "clip " + name);
                    int from = Number(tag["from"], name + " start", 0, count - 1);
                    int to = Number(tag["to"], name + " end", from, count - 1);
                    var order = Enumerable.Range(start + from, to - from + 1).ToList();
                    switch ((string)tag["direction"])
                    {
                        case "forward": break;
                        case "reverse": order.Reverse(); break;
                        case "pingpong":
                            for (int i = to-1; i > from; i--) order.Add(start+i);
                            break;
                        default: throw new InvalidDataException("Invalid direction for " + name);
                    }
                    plan.Clips.Add(new Clip { Name = name, Order = order.ToArray() });
                }
            }
            Require(plan.Frames.Count > 0, "empty atlas");
            return plan;
        }
    }

    // Only this generated snapshot is registered with Unity's importer.
    public sealed class AtlasSnapshot
    {
        public string Format = "atelier-snapshot-1";
        public string Index;
        public byte[][] Pages;

        public static AtlasSnapshot Capture(string file)
        {
            string index = File.ReadAllText(file);
            var plan = AtlasPlan.Parse(index);
            string dir = Path.GetDirectoryName(file);
            return new AtlasSnapshot { Index = index,
                Pages = plan.Pages.Select(page => File.ReadAllBytes(Path.Combine(dir, page.File))).ToArray() };
        }

        public string Encode() => JsonConvert.SerializeObject(this);

        public static AtlasSnapshot Decode(string text)
        {
            var obj = JObject.Parse(text);
            if ((string)obj["Format"] != "atelier-snapshot-1")
                throw new InvalidDataException("Expected an Atelier snapshot");
            return obj.ToObject<AtlasSnapshot>();
        }
    }
}
