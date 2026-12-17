using System.Linq;
using UnityEngine;
using UnityEngine.Playables;

public sealed class FinchDemo : MonoBehaviour
{
    PlayableGraph graph;

    void Start()
    {
        var camera = new GameObject("Camera").AddComponent<Camera>();
        camera.orthographic = true;
        camera.orthographicSize = 0.65f;
        camera.clearFlags = CameraClearFlags.SolidColor;
        camera.backgroundColor = new Color(0.09f, 0.12f, 0.2f);
        camera.transform.position = new Vector3(0, 0, -10);
        var atlas = Resources.Load<Atelier.AtelierAtlas>("birds");
        var clip = atlas.clips.First(c => c.name == "finch__glide");
        gameObject.AddComponent<SpriteRenderer>().sprite = atlas.sprites.First(s => s.name == "finch_0");
        var animator = gameObject.AddComponent<Animator>();
        AnimationPlayableUtilities.PlayClip(animator, clip, out graph);
    }

    void OnDestroy()
    {
        if (graph.IsValid()) graph.Destroy();
    }
}
