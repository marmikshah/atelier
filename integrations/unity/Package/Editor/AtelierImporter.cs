using System;
using System.IO;
using System.Linq;
using UnityEditor;
using UnityEditor.AssetImporters;
using UnityEngine;

namespace Atelier.Import
{
    [ScriptedImporter(2, "atelieratlas")]
    public sealed class AtelierImporter : ScriptedImporter
    {
        [Min(1)] public int pixelsPerUnit = 16;

        [MenuItem("Assets/Atelier/Import selected atlas", true)]
        static bool Enabled() => AssetDatabase.GetAssetPath(Selection.activeObject)
            .EndsWith(".json", StringComparison.OrdinalIgnoreCase);

        [MenuItem("Assets/Atelier/Import selected atlas")]
        static void ImportSelected()
        {
            try { Selection.activeObject = Import(AssetDatabase.GetAssetPath(Selection.activeObject)); }
            catch (Exception error) { Debug.LogError("Atelier import failed. " + error.Message); }
        }

        public static AtelierAtlas Import(string file)
        {
            var snapshot = AtlasSnapshot.Capture(file);
            var pages = DecodePages(snapshot, AtlasPlan.Parse(snapshot.Index));
            foreach (var page in pages) DestroyImmediate(page);
            string output = Path.ChangeExtension(file, ".atelieratlas");
            if (File.Exists(output)) AtlasSnapshot.Decode(File.ReadAllText(output));
            string temp = output + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try
            {
                File.WriteAllText(temp, snapshot.Encode());
                if (File.Exists(output)) File.Replace(temp, output, null);
                else File.Move(temp, output);
            }
            finally { if (File.Exists(temp)) File.Delete(temp); }
            AssetDatabase.ImportAsset(output, ImportAssetOptions.ForceSynchronousImport | ImportAssetOptions.ForceUpdate);
            return AssetDatabase.LoadAssetAtPath<AtelierAtlas>(output);
        }

        static Texture2D[] DecodePages(AtlasSnapshot snapshot, AtlasPlan plan)
        {
            if (snapshot.Pages.Length != plan.Pages.Count) throw new InvalidDataException("Missing page");
            var images = new Texture2D[plan.Pages.Count];
            try
            {
                for (int i = 0; i < images.Length; i++)
                {
                    var image = images[i] = new Texture2D(2, 2, TextureFormat.RGBA32, false);
                    var page = plan.Pages[i];
                    if (!ImageConversion.LoadImage(image, snapshot.Pages[i]) ||
                        image.width != page.Width || image.height != page.Height)
                        throw new InvalidDataException("Invalid page " + page.File);
                }
                return images;
            }
            catch
            {
                foreach (var image in images) if (image != null) DestroyImmediate(image);
                throw;
            }
        }

        public override void OnImportAsset(AssetImportContext context)
        {
            var snapshot = AtlasSnapshot.Decode(File.ReadAllText(context.assetPath));
            var plan = AtlasPlan.Parse(snapshot.Index);
            var pages = DecodePages(snapshot, plan);
            try
            {
                var atlas = ScriptableObject.CreateInstance<AtelierAtlas>();
                atlas.name = Path.GetFileNameWithoutExtension(context.assetPath);
                context.AddObjectToAsset("atlas", atlas);
                atlas.sprites = plan.Frames.Select(frame => {
                    // Restore the whole canvas. This also supports pivots outside a tiny trimmed rectangle.
                    var texture = new Texture2D(frame.SourceWidth, frame.SourceHeight, TextureFormat.RGBA32, false) {
                        name = frame.Name + "_pixels", filterMode = FilterMode.Point, wrapMode = TextureWrapMode.Clamp
                    };
                    texture.SetPixels32(new Color32[texture.width * texture.height]);
                    var pixels = pages[frame.Page].GetPixels(frame.Left, frame.Bottom, frame.Width, frame.Height);
                    texture.SetPixels(frame.DestinationX, frame.DestinationY, frame.Width, frame.Height, pixels);
                    texture.Apply(false);
                    var sprite = Sprite.Create(texture, new Rect(0, 0, texture.width, texture.height),
                        new Vector2(0.5f, 0.5f), Mathf.Max(1, pixelsPerUnit), 0, SpriteMeshType.FullRect);
                    sprite.name = frame.Name;
                    context.AddObjectToAsset("pixels:" + frame.Name, texture);
                    context.AddObjectToAsset("sprite:" + frame.Name, sprite);
                    return sprite;
                }).ToArray();
                atlas.clips = plan.Clips.Select(animation => {
                    var clip = new AnimationClip { name = animation.Name, frameRate = 1000 };
                    long time = 0;
                    var keys = animation.Order.Select(i => {
                        var key = new ObjectReferenceKeyframe { time = time / 1000f, value = atlas.sprites[i] };
                        time += plan.Frames[i].Milliseconds;
                        return key;
                    }).ToList();
                    // Unity holds the last sprite key for one sample (1 ms at 1000 Hz).
                    // End on the final millisecond, skipping a duplicate for a 1 ms frame.
                    if (plan.Frames[animation.Order.Last()].Milliseconds > 1)
                        keys.Add(new ObjectReferenceKeyframe { time = (time - 1) / 1000f, value = keys.Last().value });
                    var binding = EditorCurveBinding.PPtrCurve("", typeof(SpriteRenderer), "m_Sprite");
                    AnimationUtility.SetObjectReferenceCurve(clip, binding, keys.ToArray());
                    var settings = AnimationUtility.GetAnimationClipSettings(clip);
                    settings.loopTime = true;
                    AnimationUtility.SetAnimationClipSettings(clip, settings);
                    context.AddObjectToAsset("clip:" + clip.name, clip);
                    return clip;
                }).ToArray();
                context.SetMainObject(atlas);
            }
            finally { foreach (var page in pages) DestroyImmediate(page); }
        }
    }
}
