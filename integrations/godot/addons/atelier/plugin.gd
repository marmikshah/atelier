@tool
extends EditorPlugin

var panel: VBoxContainer
var report: RichTextLabel
var executable: LineEdit
var manifest: LineEdit

func _enter_tree() -> void:
	panel = VBoxContainer.new()
	panel.custom_minimum_size.y = 210
	executable = picker("Choose CLI", "Absolute path to the Atelier executable")
	manifest = picker("Choose manifest", "Path to atelier.toml")
	var actions := HBoxContainer.new()
	panel.add_child(actions)
	button(actions, "Build project", build_project)
	button(actions, "Open PNG or SpriteFrames", func(): select_file(open_output, true, ["*.png","*.tres"]))
	button(actions, "Import packed atlas", func(): select_file(import_index, true, ["*.json"]))
	report = RichTextLabel.new()
	report.size_flags_vertical = Control.SIZE_EXPAND_FILL
	report.selection_enabled = true
	panel.add_child(report)
	add_control_to_bottom_panel(panel, "Atelier")

func _exit_tree() -> void:
	remove_control_from_bottom_panel(panel)
	panel.queue_free()

func button(parent: Control, label: String, action: Callable) -> void:
	var control := Button.new()
	control.text = label
	control.pressed.connect(action)
	parent.add_child(control)

func picker(label: String, hint: String) -> LineEdit:
	var row := HBoxContainer.new()
	panel.add_child(row)
	var field := LineEdit.new()
	field.placeholder_text = hint
	field.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	row.add_child(field)
	button(row, label, func(): select_file(func(path): field.text = path, false, []))
	return field

func select_file(callback: Callable, project_only: bool, filters: PackedStringArray) -> void:
	var dialog := EditorFileDialog.new()
	dialog.access = EditorFileDialog.ACCESS_RESOURCES if project_only else EditorFileDialog.ACCESS_FILESYSTEM
	dialog.file_mode = EditorFileDialog.FILE_MODE_OPEN_FILE
	dialog.filters = filters
	dialog.file_selected.connect(callback)
	dialog.visibility_changed.connect(func():
		if not dialog.visible:
			dialog.queue_free()
	)
	panel.add_child(dialog)
	dialog.popup_centered_ratio(0.65)

func build_project() -> void:
	var result := preload("build.gd").run(executable.text, manifest.text)
	if result.ok:
		EditorInterface.get_resource_filesystem().scan()
		report.text = "Built %s\nCached %s\nOutput %s" % [result.built, result.skipped, result.output]
	else:
		report.text = str(result.error)

func open_output(path: String) -> void:
	var resource := ResourceLoader.load(path, "", ResourceLoader.CACHE_MODE_REPLACE)
	if resource is SpriteFrames or resource is Texture2D:
		EditorInterface.inspect_object(resource)
		report.text = path
	else:
		report.text = "Expected a PNG or SpriteFrames resource."

func import_index(path: String) -> void:
	var loader = preload("atlas.gd").new()
	var frames = loader.import_index(path)
	if frames == null:
		report.text = loader.error
		return
	EditorInterface.get_resource_filesystem().scan()
	EditorInterface.inspect_object(frames)
	report.text = "Imported %s animations into %s" % [frames.get_animation_names().size(), frames.resource_path]
