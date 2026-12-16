extends SceneTree

func _init():
	var args := OS.get_cmdline_user_args()
	var builder = preload("res://addons/atelier/build.gd")
	var report = builder.run(args[0],args[1])
	if not report.ok or report.built.size() + report.skipped.size() != 2:
		printerr(report)
		quit(1)
		return
	var dir = args[1].get_base_dir()
	var output: String = dir.path_join("generated/coin.png")
	var hash_before := FileAccess.get_sha256(output)
	# The harness creates an isolated copy of the example for this test.
	if not FileAccess.file_exists(dir.path_join(".test-project")):
		quit(1)
		return
	DirAccess.remove_absolute(dir.path_join("coin.adsl"))
	var failure = builder.run(args[0], args[1])
	if failure.ok or not failure.error.contains("coin") or hash_before != FileAccess.get_sha256(output) or hash_before.is_empty():
		printerr(failure)
		quit(1)
		return
	print("Coin and spark build checks passed")
	quit()
