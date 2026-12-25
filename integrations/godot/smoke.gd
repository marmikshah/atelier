extends SceneTree

func _init():
	var loader = preload("res://addons/atelier/atlas.gd").new()
	var index = "res://fixture/birds.json"
	var frames = loader.import_index(index)
	if not frames:
		printerr(loader.error)
		quit(1)
		return
	var glide = "finch__glide"
	var first = frames.get_frame_texture(glide, 0)
	var third = frames.get_frame_texture(glide, 2)
	var valid = (
		frames.get_frame_count(glide) == 4 and frames.get_frame_duration(glide, 3) == 80
		and frames.get_frame_duration("finch__rewind", 0) == 160
		and frames.get_frame_count("finch__hover") == 1 and frames.get_frame_duration("star", 0) == 1
		and frames.get_animation_speed(glide) == 1000 and first.get_size() == Vector2(12,10)
		and first.margin.position == Vector2(2,3) and third.margin.position == Vector2(2,1)
		and first.region == third.region and first.atlas == third.atlas
		and first.atlas != frames.get_frame_texture(glide,1).atlas
		and frames.get_frame_texture("finch__blink",3).region.size == Vector2.ONE
	)
	if not valid or not loader.import_index(index):
		printerr("Layout, timing or reimport failed ", loader.error)
		quit(1)
		return
	var file = "res://fixture/birds.atelier.tres"
	var hash_before = FileAccess.get_sha256(file)
	if not FileAccess.file_exists("res://art/.test-project"):
		quit(1)
		return
	var broken = "res://fixture/birds-1.png"
	DirAccess.rename_absolute(broken, broken + ".hidden")
	var rejected = loader.import_index(index) == null
	DirAccess.rename_absolute(broken + ".hidden", broken)
	if not rejected or hash_before != FileAccess.get_sha256(file):
		printerr("Failed import replaced the last good resource")
		quit(1)
		return
	print("Atelier animation checks passed")
	quit()
