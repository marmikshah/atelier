# Atelier for Unity

The local package targets Unity 6 (6000.0). The snapshot and layout code was exercised with .NET 8. The Unity Editor import, scene and EditMode tests still need verification in Unity.

## Play the sample

Open **Sample** as a project in Unity Hub, then open **Assets/Finch.unity** and press Play. The scene loads the checked-in two-page snapshot and plays the finch's glide clip. Run **Window → General → Test Runner → EditMode → Run All** to test pixels, timings, a page reorder, subasset identifiers and failure recovery.

## Import your art

1. Use Package Manager → **Install package from disk** and select **Package/package.json**. The sample already references it.
2. [Pack the shared fixture](../fixtures/) or your own artwork. Copy the JSON index and its sibling PNG pages under Assets.
3. Select the JSON in the Project view and choose **Assets → Atelier → Import selected atlas**. Expand the new **.atelieratlas** asset. Drop a sprite on a SpriteRenderer or play a clip on an Animation component on the same GameObject. Untagged sprites get one full-length loop. Tags are named **sprite__tag**.
4. To update the art, replace the source files and repeat the action. Keep the generated asset and its .meta file in version control. The importer reads a validated snapshot and never registers for JSON. Missing or malformed inputs fail before replacing the snapshot. Unrelated files are left alone.

The [scripted importer](https://docs.unity3d.com/6000.0/Documentation/Manual/ScriptedImporters.html) keys subassets by sprite name and frame ordinal or clip name. Page changes preserve those identifiers. Renaming a sprite or changing frame order changes what a reference represents.

The inspector defaults to **16 pixels per unit**. Change the setting on the generated asset and click Apply. Each [sprite](https://docs.unity3d.com/6000.0/Documentation/ScriptReference/Sprite.Create.html) restores the original canvas around the trimmed rectangle, with point filtering and a central pivot. This duplicates some texture memory but retains alignment for blank, asymmetric and shared frames. Page and reconstructed canvas budgets are each 64 megapixels.

Clips use the legacy Animation component. SpriteRenderer [object keys](https://docs.unity3d.com/6000.0/Documentation/ScriptReference/AnimationUtility.SetObjectReferenceCurve.html) use accumulated milliseconds converted to float seconds. A final hold key retains the last duration. Ping-pong excludes duplicate endpoints. Actual display follows the game's update rate.

## Continuous checks

The Game engines workflow runs the production C# layout parser with .NET 8 on hosted runners. Run the same checks from the repository root.

```sh
dotnet run --project integrations/unity/Contract -- integrations/fixtures/birds.json
```

For actual import and stable subasset IDs, set `UNITY_EDITOR` to the absolute executable path of an activated Unity 6000.0.60f1 editor. Run `bash integrations/unity/test.sh` with Python 3 available. It copies the package and sample into a temporary directory and requires both EditMode cases to pass in the XML report.

The Editor job runs on pushes to master affecting engine inputs or manual runs from master when the repository variable `ATELIER_UNITY_RUNNER` names a dedicated self-hosted runner label. Provision that runner with Bash, Python 3, the editor and `UNITY_EDITOR`. Pull requests only use hosted machines. The Editor job is skipped until a licensed runner is configured.
