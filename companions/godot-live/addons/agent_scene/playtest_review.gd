@tool
extends AcceptDialog

const Options = preload("playtest_options.gd")
const MEDIA := {"before.png":"Before", "after.png":"After play", "layout.png":"After resize"}

var tabs := TabContainer.new()
var summary := TextEdit.new()
var choices := OptionButton.new()
var preview := TextureRect.new()
var caption := Label.new()
var runtime := Tree.new()
var node_details := TextEdit.new()
var receipts := []
var folder := ""


func _init() -> void:
	title = "Review local playtest"
	unresizable = false
	ok_button_text = "Close"
	add_child(tabs)
	tabs.custom_minimum_size = Vector2(300, 200)
	summary.name = "Checks and timing"
	summary.editable = false
	summary.wrap_mode = TextEdit.LINE_WRAPPING_BOUNDARY
	tabs.add_child(summary)
	var media := VBoxContainer.new()
	media.name = "Screenshots"
	tabs.add_child(media)
	media.add_child(choices)
	preview.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	preview.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
	preview.size_flags_vertical = Control.SIZE_EXPAND_FILL
	media.add_child(preview)
	caption.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	media.add_child(caption)
	var inspector := VSplitContainer.new()
	inspector.name = "Runtime scene"
	tabs.add_child(inspector)
	runtime.custom_minimum_size.y = 85
	runtime.size_flags_vertical = Control.SIZE_EXPAND_FILL
	inspector.add_child(runtime)
	node_details.custom_minimum_size.y = 70
	node_details.size_flags_vertical = Control.SIZE_EXPAND_FILL
	node_details.editable = false
	node_details.wrap_mode = TextEdit.LINE_WRAPPING_BOUNDARY
	inspector.add_child(node_details)
	runtime.item_selected.connect(func():
		var item := runtime.get_selected()
		if item:
			node_details.text = item.get_metadata(0)
			node_details.scroll_vertical = 0)
	choices.item_selected.connect(_show_frame)
	tabs.tab_changed.connect(func(index: int):
		if index == 1:
			_show_frame(choices.selected)
		else:
			preview.texture = null)
	visibility_changed.connect(func():
		if not visible:
			preview.texture = null)


# Never follow paths supplied by the game. Load one fixed file on demand,
# checking the same bounded bytes that will be parsed or decoded.
func _read(name: String, limit: int) -> PackedByteArray:
	if folder.is_empty() or (name != "report.json" and not MEDIA.has(name)):
		return []
	var parent := DirAccess.open("user://")
	if not parent or parent.is_link(folder.get_file()):
		return []
	var directory := DirAccess.open(folder)
	if not directory or directory.is_link(name):
		return []
	var file := FileAccess.open(folder.path_join(name), FileAccess.READ)
	if not file:
		return []
	var length := file.get_length()
	if length < 1 or length > limit:
		return []
	var data := file.get_buffer(length)
	return data if data.size() == length else PackedByteArray()


func _show_frame(index: int) -> void:
	preview.texture = null
	caption.text = "Cannot verify this screenshot. Check the original run folder."
	if index < 0 or index >= receipts.size():
		return
	var receipt: Dictionary = receipts[index]
	var data := _read(receipt.path, 16777216)
	if data.size() < 33 or data.size() != receipt.get("bytes") \
			or data.slice(0, 16) != "89504e470d0a1a0a0000000d49484452".hex_decode():
		return
	var hash := HashingContext.new()
	if hash.start(HashingContext.HASH_SHA256) != OK or hash.update(data) != OK \
			or hash.finish().hex_encode() != receipt.get("sha256"):
		return
	var bounds := data.slice(16, 24)
	bounds.reverse()
	var width := bounds.decode_u32(4)
	var height := bounds.decode_u32(0)
	if width < 1 or height < 1 or width > 4096 or height > 4096 or width * height > 4194304 \
			or width != receipt.get("width") or height != receipt.get("height"):
		return
	var image := Image.new()
	if image.load_png_from_buffer(data) != OK or image.get_size() != Vector2i(width, height):
		return
	preview.texture = ImageTexture.create_from_image(image)
	caption.text = "%d × %d · Frame %d · SHA-256 matched" % [width, height, receipt.frame]


# A recorded tree can include nodes created by gameplay. Keep its references
# as plain display text. Never resolve a report path against the editor.
func _runtime_scene(rows: Variant) -> bool:
	runtime.clear()
	node_details.clear()
	if not rows is Array or rows.size() > 1024:
		return false
	tabs.set_tab_disabled(2, rows.is_empty())
	var items := {}
	for row in rows:
		if not row is Dictionary or row.get("editable") != false:
			return false
		for key in ["path", "name", "type"]:
			if not row.get(key) is String or row[key].is_empty() or row[key].length() > 1024 \
					or row[key].contains("\n") or row[key].contains("\r"):
				return false
		if items.has(row.path):
			return false
		if items.is_empty():
			if row.path != "." or row.get("parent") != null:
				return false
		elif not row.get("parent") is String or not items.has(row.parent) \
				or row.path != (row.name if row.parent == "." else row.parent + "/" + row.name):
			return false
		var lines := PackedStringArray([row.path + " · " + row.type])
		for key in ["position", "worldPosition", "rotation", "scale"]:
			if not row.has(key):
				continue
			if not row[key] is Array or row[key].size() not in [1, 2, 3]:
				return false
			for component in row[key]:
				if typeof(component) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(component):
					return false
			lines.append("%s · %s" % [key, row[key]])
		for key in ["scripts", "resources"]:
			if not row.get(key) is Array:
				return false
			for path in row[key]:
				if not path is String or not path.begins_with("res://") or path.contains("..") \
						or path.contains("\n") or path.contains("\r"):
					return false
				lines.append("%s · %s" % [key, path])
		var item := runtime.create_item(items.get(row.get("parent")))
		item.set_text(0, "%s · %s" % [row.name, row.type])
		item.set_metadata(0, "\n".join(lines))
		items[row.path] = item
	if runtime.get_root():
		runtime.get_root().select(0)
	return true


# Treat the engine frames and intervals as a single recording. A point in
# the trace must agree with a sample taken at that gameplay offset.
func _measurements(run: Dictionary) -> Dictionary:
	var numbers: Variant = run.get("processFrames")
	var intervals: Variant = run.get("frameIntervalsUs")
	if not numbers is Array or not intervals is Array or numbers.is_empty() or numbers.size() > 600 \
			or numbers.size() != intervals.size() or numbers.size() != run.get("frames") \
			or not run.get("samples") is Array or run.samples.size() != floori(numbers.size() / 30.0):
		return {}
	var total := 0
	var peak := 0
	for index in numbers.size():
		for value in [numbers[index], intervals[index]]:
			if typeof(value) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(value) \
					or value < 0 or value > 2147483647 or value != floor(value):
				return {}
		if index and numbers[index] <= numbers[index - 1]:
			return {}
		total += int(intervals[index])
		if intervals[index] > intervals[peak]:
			peak = index
		if (index + 1) % 30 == 0:
			var sample: Variant = run.samples[floori(index / 30.0)]
			if not sample is Dictionary or sample.get("frame") != numbers[index] \
					or sample.get("elapsedMs") != total / 1000.0:
				return {}
	if run.get("elapsedMs") != total / 1000.0 or run.get("worstFrameMs") != intervals[peak] / 1000.0 \
			or total > 30000000 or run.get("errorCount") != 0:
		return {}
	var sorted: Array = intervals.duplicate()
	sorted.sort()
	for p in [50, 95, 99]:
		if run.get("p%dFrameMs" % p) != sorted[ceili(sorted.size() * p / 100.0) - 1] / 1000.0:
			return {}
	return {"frame":numbers[peak], "offset":peak + 1}


# Another run may use the same scene bytes but different input or layout.
# A failed run can end before any measurements exist.
func _matches_request(run: Dictionary, args: PackedStringArray) -> bool:
	var request := Options.parse(args)
	if request.is_empty() or _measurements(run).is_empty() or run.get("requestedFrames") != int(args[6]) or run.get("frames") != int(args[6]) \
			or run.get("requestedActions") != request.inputs or not run.get("inputSteps") is Array \
			or run.inputSteps.size() != request.inputs.size() or run.get("videoRequested", false) != request.video \
			or run.get("headless") != (DisplayServer.get_name() == "headless") \
			or run.get("movementTarget") != (null if args[4] == "-" else args[4]):
		return false
	for index in request.inputs.size():
		var step: Variant = run.inputSteps[index]
		if not step is Dictionary or step.get("action") != request.inputs[index] \
				or step.get("pressed") != true or step.get("released") != true \
				or step.get("pressAt") != index * 30 or step.get("releaseAt") != index * 30 + 15:
			return false
	var size := args[2].split("x")
	var first := [float(size[0]), float(size[1])]
	if run.get("requestedSize") != first or run.get("windowSize") != first or request.resize != run.has("layouts"):
		return false
	if request.resize:
		if not run.layouts is Array or run.layouts.size() != 2:
			return false
		var second := args[8].split("x")
		var expected := [first, [float(second[0]), float(second[1])]]
		for index in 2:
			var layout: Variant = run.layouts[index]
			if not layout is Dictionary or layout.get("requestedSize") != expected[index] \
					or layout.get("windowSize") != expected[index]:
				return false
			if args[9] != "-" and (not layout.get("required") is Dictionary \
					or layout.required.get("path") != args[9] or layout.required.get("state") != "inside"):
				return false
	if request.video != run.has("video") or (request.video and (not run.video is Dictionary \
			or run.video.get("path") != "playtest.webm" or run.video.get("complete") != true)):
		return false
	var media := [] if run.headless else ["before.png", "after.png"]
	if not run.headless and request.resize:
		media.append("layout.png")
	if not run.get("screenshots") is Array or run.screenshots.size() != media.size():
		return false
	for index in media.size():
		if not run.screenshots[index] is Dictionary or run.screenshots[index].get("path") != media[index]:
			return false
	return true


func present(args: PackedStringArray) -> bool:
	preview.texture = null
	choices.clear()
	receipts.clear()
	folder = ""
	if not Options.valid(args):
		return false
	folder = Options.directory(args[5])
	var data := _read("report.json", 2097152)
	var parser := JSON.new()
	if data.is_empty() or parser.parse(data.get_string_from_utf8()) != OK or not parser.data is Dictionary:
		return false
	var report: Dictionary = parser.data
	if report.get("format") != "agent-scene/1" or report.get("engine") != "godot" \
			or report.get("scene") != args[0] or not report.get("playtest") is Dictionary:
		return false
	var run: Dictionary = report.playtest
	if run.get("format") != "agent-playtest/1" or run.get("sceneSha256") != args[1] \
			or run.get("status") not in ["passed","failed"] or not run.get("checks") is Array \
			or run.checks.size() > 64 or not run.get("screenshots") is Array or run.screenshots.size() > 3:
		return false
	if run.status == "passed" and (run.checks.is_empty() or not report.get("validation") is Dictionary \
			or report.validation.get("ok") != true or not _matches_request(run, args)):
		return false
	var lines := PackedStringArray([args[0], "Saved SHA-256 · " + args[1], "",
		"Reported result · " + run.status, "Requested gameplay · %s · %s frames" % [args[2], args[6]]])
	if FileAccess.get_sha256(args[0]) != args[1]:
		lines.insert(0, "Historical run · the saved scene has changed or is unavailable.")
	if not _runtime_scene(report.get("nodes", [])):
		return false
	if runtime.get_root():
		lines.append("Runtime scene · %d nodes at final inspection" % report.nodes.size())
	var request := Options.parse(args)
	if not request.inputs.is_empty():
		lines.append("Requested input · " + " → ".join(request.inputs))
		if run.status == "passed":
			for step in run.inputSteps:
				lines.append("Recorded %s · gameplay frames %d–%d (release)" % [step.action, step.pressAt, step.releaseAt])
	if request.resize:
		lines.append("Requested resize · " + args[8])
	if run.has("p95FrameMs"):
		for field in ["p50FrameMs", "p95FrameMs", "p99FrameMs", "worstFrameMs"]:
			if typeof(run.get(field)) not in [TYPE_FLOAT, TYPE_INT] or not is_finite(run[field]):
				return false
		lines.append("Frame intervals (ms) · p50 %.2f · p95 %.2f · p99 %.2f · worst %.2f" % [
			run.p50FrameMs, run.p95FrameMs, run.p99FrameMs, run.worstFrameMs])
		if run.status == "passed":
			var peak := _measurements(run)
			lines.append("Slowest engine frame %d · gameplay interval %d" % [peak.frame, peak.offset])
	if run.has("video"):
		lines.append("Open playtest.webm in Studio to review recorded frames.")
	lines.append("")
	for check in run.checks:
		if not check is Dictionary or not check.get("name") is String or not check.get("ok") is bool \
				or not check.get("detail") is String or check.name.length() > 128 or check.detail.length() > 2048:
			return false
		if run.status == "passed" and not check.ok:
			return false
		lines.append("%s · %s · %s" % ["Pass" if check.ok else "Fail", check.name, check.detail])
	for receipt in run.screenshots:
		if not receipt is Dictionary or not receipt.get("path") is String or not MEDIA.has(receipt.path) \
				or receipt.get("mime") != "image/png" or typeof(receipt.get("frame")) not in [TYPE_FLOAT, TYPE_INT] \
				or not is_finite(receipt.frame) or receipt.frame < 0 or receipt.frame > 2147483647:
			return false
		receipts.append(receipt)
		choices.add_item(MEDIA[receipt.path])
	summary.text = "\n".join(lines)
	summary.scroll_vertical = 0
	tabs.current_tab = 0
	tabs.set_tab_disabled(1, receipts.is_empty())
	popup_centered_clamped(Vector2i(860, 580), 0.9)
	return true
