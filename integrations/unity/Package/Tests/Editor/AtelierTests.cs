using System;
using System.Collections;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Atelier.Import;
using Newtonsoft.Json.Linq;
using NUnit.Framework;
using UnityEditor;
using UnityEditor.SceneManagement;
using UnityEngine;
using UnityEngine.SceneManagement;
using UnityEngine.TestTools;

namespace Atelier.Tests
{
    public class AtelierTests
    {
        string dir;
        string index;
        string output;

        [SetUp]
        public void CopyExample()
        {
            dir = "Assets/AtelierTests-" + Guid.NewGuid().ToString("N");
            Directory.CreateDirectory(dir);
            var snapshot = AtlasSnapshot.Decode(File.ReadAllText("Assets/Resources/birds.atelieratlas"));
            index = dir + "/birds.json";
            output = Path.ChangeExtension(index, ".atelieratlas");
            File.WriteAllText(index, snapshot.Index);
            var pages = AtlasPlan.Parse(snapshot.Index).Pages;
            for (int i = 0; i < pages.Count; i++)
                File.WriteAllBytes(Path.Combine(dir, pages[i].File), snapshot.Pages[i]);
            AssetDatabase.Refresh();
        }

        [TearDown]
        public void Cleanup() => AssetDatabase.DeleteAsset(dir);

        static string Id(UnityEngine.Object obj)
        {
            Assert.IsTrue(AssetDatabase.TryGetGUIDAndLocalFileIdentifier(obj, out string guid, out long id));
            return guid + ":" + id;
        }

        [Test]
        public void ImportsPixelsPivotsAndTimedClips()
        {
            var asset = AtelierImporter.Import(index);
            var first = asset.sprites.Single(s => s.name == "finch_0");
            Assert.AreEqual(new Vector2(6, 5), first.pivot);
            Assert.AreEqual(16, first.pixelsPerUnit);
            Assert.AreEqual(1, first.texture.GetPixel(9, 4).a);
            Assert.AreEqual(0, first.texture.GetPixel(9, 2).a);
            Assert.AreEqual(1, asset.sprites[2].texture.GetPixel(9, 6).a);
            Assert.IsTrue(asset.sprites[3].texture.GetPixels32().All(c => c.a == 0));
            Assert.IsTrue(asset.clips.Any(c => c.name == "star"));
            var clip = asset.clips.Single(c => c.name == "finch__glide");
            Assert.AreEqual(420, Mathf.RoundToInt(clip.length * 1000));
            Assert.IsTrue(clip.isLooping);
            Assert.IsFalse(clip.legacy);
            var binding = AnimationUtility.GetObjectReferenceCurveBindings(clip).Single();
            var keys = AnimationUtility.GetObjectReferenceCurve(clip, binding);
            CollectionAssert.AreEqual(new[] { "finch_0", "finch_1", "finch_2", "finch_1", "finch_1" },
                keys.Select(k => k.value.name));
            CollectionAssert.AreEqual(new[] { 0, 100, 180, 340, 419 },
                keys.Select(k => Mathf.RoundToInt(k.time * 1000)));
        }

        [Test]
        public void OneMillisecondHoldIsNotExtended()
        {
            var data = JObject.Parse(File.ReadAllText(index));
            data["sprites"]["star"]["frames"][0]["duration_ms"] = 1;
            File.WriteAllText(index, data.ToString());
            var clip = AtelierImporter.Import(index).clips.Single(c => c.name == "star");
            Assert.AreEqual(1, Mathf.RoundToInt(clip.length * 1000));
        }

        [Test]
        public void RepackedPagesKeepSubassetIdsAndInvalidInputLeavesTheOriginal()
        {
            var asset = AtelierImporter.Import(index);
            var ids = asset.sprites.Select(Id).Concat(asset.clips.Select(Id)).ToArray();
            var data = JObject.Parse(File.ReadAllText(index));
            var pages = (JArray)data["pages"];
            data["pages"] = new JArray(pages.Reverse());
            foreach (var page in data.SelectTokens("sprites.*.frames[*].page").ToArray())
                page.Replace(1 - (int)page);
            File.WriteAllText(index, data.ToString());
            asset = AtelierImporter.Import(index);
            CollectionAssert.AreEqual(ids, asset.sprites.Select(Id).Concat(asset.clips.Select(Id)));
            var good = File.ReadAllBytes(output);
            var invalid = data.DeepClone();
            invalid["sprites"]["finch"]["frames"][0]["rect"][0] = 200;
            File.WriteAllText(index, invalid.ToString());
            Assert.Throws<InvalidDataException>(() => AtelierImporter.Import(index));
            File.WriteAllText(index, data.ToString());
            File.Delete(dir + "/birds-1.png");
            Assert.Throws<FileNotFoundException>(() => AtelierImporter.Import(index));
            CollectionAssert.AreEqual(good, File.ReadAllBytes(output));
        }
    }

    public class FinchSceneTests
    {
        [UnityTest]
        public IEnumerator FinchScenePlaysTheGlideLoop()
        {
            yield return new EnterPlayMode();
            EditorSceneManager.LoadSceneInPlayMode("Assets/Finch.unity", new LoadSceneParameters(LoadSceneMode.Single));
            var frames = new List<string>();
            float previousStep = Time.captureDeltaTime;
            try
            {
                // Step by 10 ms so even a slow runner sees every sprite in the 420 ms loop.
                Time.captureDeltaTime = 0.01f;
                yield return null;
                var renderer = GameObject.Find("Finch")?.GetComponent<SpriteRenderer>();
                for (int i = 0; i < 100 && frames.Count < 5; i++)
                {
                    string name = renderer?.sprite?.name;
                    if (name != null && (frames.Count == 0 || frames.Last() != name))
                        frames.Add(name);
                    yield return null;
                }
            }
            finally { Time.captureDeltaTime = previousStep; }
            yield return new ExitPlayMode();
            CollectionAssert.AreEqual(new[] { "finch_0", "finch_1", "finch_2", "finch_1", "finch_0" }, frames);
        }
    }
}
