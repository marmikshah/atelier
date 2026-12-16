@tool
extends RefCounted

static func run(executable: String, manifest: String) -> Dictionary:
	if executable.is_empty() or manifest.is_empty():
		return {"ok":false, "error":"Select the Atelier executable and project manifest."}
	var output := []
	var code := OS.execute(executable, ["build", "--manifest-path", manifest, "--json"], output, true)
	for chunk in output:
		for line in str(chunk).split("\n"):
			if not line.begins_with("{"):
				continue
			var report = JSON.parse_string(line)
			if report is Dictionary and report.has("ok") and (code == 0 or report.ok == false):
				return report
	return {"ok":false, "error":"Atelier exited with code %s. Check the selected executable and manifest.\n%s" % [code, "\n".join(output)]}
