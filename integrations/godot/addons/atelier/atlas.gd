@tool
extends RefCounted
## Build a self-contained SpriteFrames resource before replacing a previous import.

const OWNER := "atelier_v1"
var error := ""

func fail(message: String) -> SpriteFrames:
	error = message
	return null

func integer(n, minimum := 0, maximum := 8192) -> bool:
	return (n is int or n is float) and n >= minimum and n <= maximum and floor(n) == n

func vector(values, size: int) -> bool:
	if not values is Array or values.size() != size:
		return false
	for n in values:
		if not integer(n):
			return false
	return true

func read(index: String) -> SpriteFrames:
	error = ""
	if not FileAccess.file_exists(index):
		return fail("Missing index " + index)
	var data = JSON.parse_string(FileAccess.get_file_as_string(index))
	if not data is Dictionary or data.get("version") != 1:
		return fail("Expected an Atelier version 1 atlas")
	if not data.get("pages") is Array or not data.get("sprites") is Dictionary or data.sprites.is_empty():
		return fail("Missing pages or sprites")
	var pages := []
	var pixels := 0
	for page in data.pages:
		if not page is Dictionary or not page.get("file") is String:
			return fail("Invalid page")
		var file: String = page.file
		if file != file.get_file() or not file.ends_with(".png") or file.contains("\\") or file.contains(":"):
			return fail("Expected a sibling PNG page")
		if not integer(page.get("width"), 1) or not integer(page.get("height"), 1):
			return fail("Invalid page dimensions for " + file)
		pixels += int(page.width * page.height)
		if pixels > 67108864:
			return fail("Atlas exceeds the page pixel limit")
		var path := index.get_base_dir().path_join(file)
		if not FileAccess.file_exists(path):
			return fail("Missing page " + file)
		var image := Image.load_from_file(path)
		if image == null or image.get_size() != Vector2i(page.width, page.height):
			return fail("Cannot decode page at declared size " + file)
		pages.append(ImageTexture.create_from_image(image))
	var result := SpriteFrames.new()
	result.remove_animation("default")
	for key in data.sprites:
		var sprite = data.sprites[key]
		if not sprite is Dictionary or not vector(sprite.get("source_size"), 2) or sprite.source_size.min() <= 0:
			return fail("Invalid canvas for " + key)
		if not sprite.get("frames") is Array or sprite.frames.is_empty() or not sprite.get("tags") is Array:
			return fail("Missing frames or tags for " + key)
		var frames := []
		for frame in sprite.frames:
			if not frame is Dictionary or not integer(frame.get("page"), 0, pages.size()-1):
				return fail("Invalid page for " + key)
			if not vector(frame.get("rect"), 4) or not vector(frame.get("offset"), 2) or not integer(frame.get("duration_ms"), 1, 4294967295):
				return fail("Invalid frame for " + key)
			var rect: Array = frame.rect
			var texture := AtlasTexture.new()
			texture.atlas = pages[int(frame.page)]
			texture.region = Rect2(rect[0], rect[1], rect[2], rect[3])
			var canvas := Vector2(sprite.source_size[0], sprite.source_size[1])
			var offset := Vector2(frame.offset[0], frame.offset[1])
			texture.margin = Rect2(offset, canvas - texture.region.size)
			texture.filter_clip = true
			if not texture.region.has_area() or not Rect2(Vector2.ZERO, texture.atlas.get_size()).encloses(texture.region):
				return fail("Frame outside page for " + key)
			if not Rect2(Vector2.ZERO, canvas).encloses(Rect2(offset, texture.region.size)):
				return fail("Frame outside canvas for " + key)
			frames.append(texture)
		var tags: Array = sprite.tags
		if tags.is_empty():
			tags = [{"name":"", "from":0, "to":frames.size()-1, "direction":"forward"}]
		for tag in tags:
			if not tag is Dictionary or not tag.get("name") is String or tag.get("direction") not in ["forward","reverse","pingpong"]:
				return fail("Invalid tag for " + key)
			if not integer(tag.get("from"), 0, frames.size()-1) or not integer(tag.get("to"), int(tag.from), frames.size()-1):
				return fail("Invalid tag range for " + key)
			var animation: String = key if tag.name.is_empty() else key + "__" + tag.name
			if result.has_animation(animation):
				return fail("Duplicate animation " + animation)
			var order := range(int(tag.from), int(tag.to)+1)
			if tag.direction == "reverse":
				order.reverse()
			elif tag.direction == "pingpong":
				order.append_array(range(int(tag.to)-1, int(tag.from), -1))
			result.add_animation(animation)
			result.set_animation_loop(animation, true)
			result.set_animation_speed(animation, 1000)
			for i in order:
				result.add_frame(animation, frames[i], sprite.frames[i].duration_ms)
	result.set_meta(OWNER, true)
	return result

func import_index(index: String) -> SpriteFrames:
	var frames := read(index)
	if frames == null:
		return null
	var output := index.get_basename() + ".atelier.tres"
	if FileAccess.file_exists(output):
		var old := ResourceLoader.load(output, "SpriteFrames", ResourceLoader.CACHE_MODE_IGNORE)
		if not old is SpriteFrames or not old.has_meta(OWNER):
			return fail("Refusing to replace an unrelated file " + output)
	var temporary := output.get_base_dir().path_join(".atelier-%s.tres" % Time.get_ticks_usec())
	var status := ResourceSaver.save(frames, temporary)
	if status == OK:
		status = DirAccess.rename_absolute(temporary, output)
	if status != OK:
		DirAccess.remove_absolute(temporary)
		return fail("Could not save " + output + " · " + error_string(status))
	return ResourceLoader.load(output, "SpriteFrames", ResourceLoader.CACHE_MODE_REPLACE)
