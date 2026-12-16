extends SceneTree

func _init():
	check.call_deferred()

func check():
	var sheet = load("res://art/generated/coin.tres")
	if not sheet is SpriteFrames or sheet.get_frame_count("spin") != 4 or not load("res://art/generated/coin.png") is Texture2D:
		printerr("Direct sheet import failed")
		quit(1)
		return
	var scene = load("res://finch.tscn").instantiate()
	root.add_child(scene)
	await process_frame
	var start = scene.frame
	for i in range(60):
		await process_frame
		if scene.is_playing() and scene.frame != start:
			print("Finch playback passed without the CLI")
			quit()
			return
	quit(1)
