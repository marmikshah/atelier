# Atelier for Unity

Import an Atelier atlas as sprites and looping animation clips for Unity 6. The Editor tests passed on macOS with Unity 6000.0.60f1 and 6000.7.0f1. The sample project is pinned to 6000.0.60f1.

## Play the sample

Open **Sample** as a project in Unity Hub, then open **Assets/Finch.unity** and press Play. The scene loads the checked-in two-page snapshot and plays the finch’s 420 ms glide loop through frames `0 → 1 → 2 → 1`. Run **Window → General → Test Runner → EditMode → Run All** to check pixels, timing, stable references after repacking and recovery from missing pages. The playback test enters Play Mode and watches the sprite change in the sample scene.

## Import your art

1. Use Package Manager → **Install package from disk** and select **Package/package.json**. The sample already references it.
2. [Pack the shared fixture](../fixtures/) or your own artwork. Copy the JSON index and its sibling PNG pages under Assets.
3. Select the JSON in the Project view and choose **Assets → Atelier → Import selected atlas**. Expand the new **.atelieratlas** asset. Drop a sprite on a SpriteRenderer. To play a clip, drag it into an Animator Controller and assign the controller to an Animator on the same GameObject. [FinchDemo.cs](Sample/Assets/FinchDemo.cs) shows how to play a clip from code without a controller. Untagged sprites get one full-length loop. Tags are named **sprite__tag**.
4. To update the art, replace the source files and repeat the action. Keep the generated asset and its .meta file in version control. The importer reads a validated snapshot and never registers for JSON. Missing or malformed inputs fail before replacing the snapshot. Unrelated files are left alone.

The [scripted importer](https://docs.unity3d.com/6000.0/Documentation/Manual/ScriptedImporters.html) keys subassets by sprite name and frame ordinal or clip name. Page changes preserve those identifiers. Renaming a sprite or changing frame order changes what a reference represents.

The inspector defaults to **16 pixels per unit**. Change the setting on the generated asset and click Apply. Each [sprite](https://docs.unity3d.com/6000.0/Documentation/ScriptReference/Sprite.Create.html) restores the original canvas around the trimmed rectangle, with point filtering and a central pivot. This duplicates some texture memory but retains alignment for blank, asymmetric and shared frames. Page and reconstructed canvas budgets are each 64 megapixels.

**Upgrading an existing project**

Unity reimports existing `.atelieratlas` files when the importer version changes. If a scene uses the legacy Animation component, switch it to an Animator and assign the reimported clips. The sprite and clip names stay the same.

SpriteRenderer [object keys](https://docs.unity3d.com/6000.0/Documentation/ScriptReference/AnimationUtility.SetObjectReferenceCurve.html) use accumulated milliseconds converted to float seconds. Unity counts the final key as one sample. At 1000 Hz, the last key of a 420 ms clip starts at 419 ms. Ping-pong excludes duplicate endpoints. Actual display follows the game's update rate.

## Continuous checks

The Game engines workflow runs the production C# layout parser with .NET 8 on hosted runners. Run the same checks from the repository root.

```sh
dotnet run --project integrations/unity/Contract -- integrations/fixtures/birds.json
```

To run all four tests, set `UNITY_EDITOR` to an activated Editor executable and have Python 3 available. Use `unity editors --installed` to list versions if you have the Unity CLI. On macOS with Unity 6000.7.0f1 installed through Hub, run the following from the repository root.

```sh
export UNITY_EDITOR="/Applications/Unity/Hub/Editor/6000.7.0f1/Unity.app/Contents/MacOS/Unity"
bash integrations/unity/test.sh
```

The script copies the package and sample into a temporary folder, so project upgrades leave the checkout untouched. On Apple silicon, the [Unity 6.0 Editor requires Rosetta 2](https://docs.unity3d.com/6000.0/Documentation/Manual/system-requirements.html).

The Editor job runs on pushes to master affecting engine inputs or manual runs from master when the repository variable `ATELIER_UNITY_RUNNER` names a dedicated self-hosted runner label. Provision that runner with Bash, Python 3, the editor and `UNITY_EDITOR`. Pull requests only use hosted machines. The Editor job is skipped until a licensed runner is configured.
