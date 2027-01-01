@tool
extends RefCounted

const Options = preload("playtest_options.gd")
const Video = preload("playtest_video.gd")

var folder := ""


func create(token: String) -> bool:
	if not folder.is_empty() or token.length() != 24 or not token.is_valid_hex_number(false):
		return false
	var destination := Options.directory(token)
	if DirAccess.make_dir_absolute(destination) != OK:
		return false
	folder = destination
	return true


func _store(name: String, data: PackedByteArray) -> bool:
	# Only fixed filenames in the fresh run directory. Never reuse previous output.
	if folder.is_empty() or name not in ["before.png", "after.png", "layout.png", "playtest.webm", "report.json"]:
		return false
	var parent := DirAccess.open("user://")
	var directory := DirAccess.open(folder)
	var path := folder.path_join(name)
	if not parent or parent.is_link(folder.get_file()) or not directory or directory.is_link(name) \
			or FileAccess.file_exists(path) or data.is_empty():
		return false
	var file := FileAccess.open(path, FileAccess.WRITE)
	if not file:
		return false
	file.store_buffer(data)
	file.flush()
	var success := file.get_error() == OK and file.get_length() == data.size()
	file.close()
	return success


func screenshot(name: String, image: Image, frame: int) -> Dictionary:
	if name not in ["before.png", "after.png", "layout.png"] or not image or image.is_empty() \
			or image.get_width() > 4096 or image.get_height() > 4096 \
			or image.get_width() * image.get_height() > 4194304:
		return {}
	var png := image.save_png_to_buffer()
	if png.size() > 16777216 or not _store(name, png):
		return {}
	var digest := FileAccess.get_sha256(folder.path_join(name))
	if digest.is_empty():
		return {}
	return {"path":name, "bytes":png.size(), "mime":"image/png", "sha256":digest,
		"width":image.get_width(), "height":image.get_height(), "frame":frame}


func save_video(video: Video, duration_ms: int, complete: bool) -> Dictionary:
	var data := video.encode(duration_ms)
	if data.is_empty() or data.size() > Video.MAX_BYTES or not _store("playtest.webm", data):
		return {}
	var digest := FileAccess.get_sha256(folder.path_join("playtest.webm"))
	if digest.is_empty():
		return {}
	return {"path":"playtest.webm", "bytes":data.size(), "mime":"video/webm", "codec":"vp8",
		"sha256":digest, "width":video.size.x, "height":video.size.y, "durationMs":duration_ms,
		"frames":video.frames, "complete":complete and video.error.is_empty()}


func save_report(report: Dictionary) -> bool:
	var data := JSON.stringify(report, "", true, true).to_utf8_buffer()
	return data.size() <= 2097152 and _store("report.json", data)
