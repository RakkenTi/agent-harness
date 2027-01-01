extends SceneTree

# This runs only in a separate, user-confirmed local Godot game process.
const Options = preload("playtest_options.gd")
const Report = preload("scene_report.gd")
const Video = preload("playtest_video.gd")
const Metrics = preload("playtest_metrics.gd")

class ErrorCounter extends Logger:
	var lock := Mutex.new()
	var errors := 0
	var warnings := 0
	var locations := []

	func _log_error(_function: String, file: String, line: int, _code: String, _rationale: String,
			_editor_notify: bool, kind: int, _backtraces: Array[ScriptBacktrace]) -> void:
		lock.lock()
		if kind == Logger.ERROR_TYPE_WARNING:
			warnings += 1
		else:
			errors += 1
			if locations.size() < 10 and file.begins_with("res://") and file.ends_with(".gd") \
					and Options.valid_path(file.trim_prefix("res://").trim_suffix(".gd")):
				locations.append({"script":file, "line":line})
		lock.unlock()

var counter := ErrorCounter.new()
var args := PackedStringArray()
var request := {}
var output := preload("playtest_output.gd").new()
var video: Video
var scene_id := 0
var held := ""
var target: Node
var result := {"format":"agent-playtest/1", "status":"incomplete", "frames":0,
	"checks":[], "screenshots":[], "samples":[], "inputSteps":[]}


func _initialize() -> void:
	args = OS.get_cmdline_user_args()
	request = Options.parse(args)
	if request.is_empty() or FileAccess.get_sha256(args[0]) != args[1]:
		printerr("Invalid playtest or changed scene. Review again.")
		quit(2)
		return
	if request.video:
		if DisplayServer.get_name() == "headless":
			printerr("Video capture requires a graphical viewport.")
			quit(2)
			return
		video = Video.new()
		result.videoRequested = true
	if not output.create(args[5]):
		printerr("Cannot create a fresh playtest folder.")
		quit(2)
		return
	OS.add_logger(counter)
	_run.call_deferred()


func _check(label: String, ok: bool, detail: String) -> void:
	result.checks.append({"name":label, "ok":ok, "detail":detail})


func _same_scene() -> bool:
	return is_instance_valid(current_scene) and current_scene.get_instance_id() == scene_id \
		and current_scene.scene_file_path == args[0] and not current_scene.is_queued_for_deletion()


func _send_action(action: String, pressed: bool) -> void:
	var event := InputEventAction.new()
	event.action = action
	event.pressed = pressed
	event.strength = 1.0 if pressed else 0.0
	Input.parse_input_event(event)
	Input.flush_buffered_events()


func _position() -> Array:
	if is_instance_valid(target) and target.is_inside_tree() and not target.is_queued_for_deletion() \
			and _same_scene() and str(current_scene.get_path_to(target)) == result.movementTarget \
			and target.global_position.is_finite():
		return Report.coordinates(target.global_position)
	return []


func _available(action: String) -> bool:
	if not InputMap.has_action(action) or Input.is_action_pressed(action):
		_check("Input available", false, action + " missing or already pressed.")
		return false
	return true


func _press(action: String) -> bool:
	if not _available(action):
		return false
	var step := {"action":action, "pressFrame":Engine.get_process_frames(), "pressAt":result.frames}
	if result.movementTarget != null:
		step.startPosition = _position()
		if step.startPosition.is_empty():
			_check("Movement target", false, "Target changed before " + action)
			return false
	result.inputSteps.append(step)
	held = action
	_send_action(action, true)
	step.pressed = InputMap.has_action(action) and Input.is_action_pressed(action)
	_check("Input pressed", step.pressed, "%s · game frame %d" % [action, step.pressFrame])
	return step.pressed


func _release() -> bool:
	if held.is_empty():
		return true
	var step: Dictionary = result.inputSteps.back()
	var action := held
	held = ""
	step.releaseAt = result.frames
	step.releaseFrame = Engine.get_process_frames()
	var observed := InputMap.has_action(action) and Input.is_action_pressed(action)
	if InputMap.has_action(action):
		_send_action(action, false)
	step.released = InputMap.has_action(action) and not Input.is_action_pressed(action)
	var ok: bool = observed and step.released and step.releaseAt - step.pressAt == 15
	var detail := "%s · game frame %d" % [action, step.releaseFrame]
	if result.movementTarget != null:
		step.endPosition = _position()
		if step.endPosition.is_empty():
			ok = false
			detail += " · movement target lost"
		else:
			detail += " · %s → %s" % [step.startPosition, step.endPosition]
	_check("Input released", ok, detail)
	return ok


func _viewport_image() -> Image:
	if DisplayServer.get_name() == "headless" or not _same_scene() or not RenderingServer.is_render_loop_enabled():
		return null
	var texture := root.get_texture()
	if not texture or texture.get_width() > 4096 or texture.get_height() > 4096 \
			or texture.get_width() * texture.get_height() > 4194304:
		return null
	return texture.get_image()


func _capture(name: String) -> bool:
	var image := _viewport_image()
	var receipt := output.screenshot(name, image, Engine.get_process_frames())
	if video and name == "before.png":
		video.capture(image, Engine.get_process_frames(), Engine.get_frames_drawn(), 0)
	if receipt.is_empty():
		return false
	result.screenshots.append(receipt)
	return true


func _run() -> void:
	var size := args[2].split("x")
	var requested := Vector2i(int(size[0]), int(size[1]))
	result.requestedSize = Report.coordinates(requested)
	result.sceneSha256 = args[1]
	result.action = null if args[3] == "-" else args[3]
	result.requestedActions = request.inputs
	result.movementTarget = null if args[4] == "-" else args[4]
	result.requestedFrames = int(args[6])
	result.displayDriver = DisplayServer.get_name()
	result.headless = result.displayDriver == "headless"
	if result.headless:
		root.size = requested
	if change_scene_to_file(args[0]) != OK:
		_check("Scene loaded", false, args[0])
		_finish()
		return
	for i in 5:
		await process_frame
	if not is_instance_valid(current_scene) or current_scene.scene_file_path != args[0]:
		_check("Scene ready", false, "The selected scene is no longer active.")
		_finish()
		return
	scene_id = current_scene.get_instance_id()
	var initial := Report.capture(current_scene)
	if initial.has("error"):
		_check("Scene inspection", false, initial.error)
		_finish()
		return
	var start: Variant = null
	if result.movementTarget != null:
		if initial.ids.has(args[4]):
			target = instance_from_id(initial.ids[args[4]]) as Node
		if not (target is Node2D or target is Node3D):
			_check("Movement target", false, "Target missing or unsupported.")
			_finish()
			return
		start = target.global_position
	if not result.headless:
		_check("Before screenshot", _capture("before.png"), "Initial game viewport")
	# Check the entire sequence before sending any input. Recheck each action
	# on its own frame in case the player or project changed it meanwhile.
	for action in request.inputs:
		if not _available(action):
			_finish()
			return
	if result.action != null and not _press(args[3]):
		_finish()
		return
	var begin := Time.get_ticks_usec()
	var last := begin
	var worst := 0
	var intervals := PackedInt64Array()
	var process_frames := PackedInt64Array()
	var moved := false
	for i in result.requestedFrames:
		await process_frame
		var now := Time.get_ticks_usec()
		result.frames += 1
		intervals.append(now - last)
		process_frames.append(Engine.get_process_frames())
		worst = maxi(worst, now - last)
		last = now
		if not _same_scene():
			break
		if is_instance_valid(target) and target.is_inside_tree() and target.global_position.is_finite() \
				and not target.global_position.is_equal_approx(start):
			moved = true
		if result.frames in [15, 45] and not _release():
			break
		if result.frames % 30 == 0:
			var sample := Metrics.sample(self, now - begin, result.headless)
			if result.movementTarget != null:
				sample.targetWorldPosition = _position()
			result.samples.append(sample)
		if now - begin >= 30000000:
			break
		if result.frames == 30 and request.inputs.size() > 1 and not _press(request.inputs[1]):
			break
		if video and video.error.is_empty() and result.frames % Video.STRIDE == 0 \
				and result.frames < result.requestedFrames:
			video.capture(_viewport_image(), Engine.get_process_frames(), Engine.get_frames_drawn(),
				floori((now - begin) / 1000.0))
	result.elapsedMs = (last - begin) / 1000.0
	result.meanFrameMs = result.elapsedMs / result.frames
	result.worstFrameMs = worst / 1000.0
	result.processFrames = process_frames
	Metrics.summarize(result, intervals)
	if result.movementTarget != null:
		_check("World position changed", moved, args[4])
	_check("Frame budget completed", result.frames == result.requestedFrames, "%d observed" % result.frames)
	_check("Measurement time limit", last - begin <= 30000000, "%.3f ms of 30000" % result.elapsedMs)
	_check("Scene remained active", _same_scene(), args[0])
	if not result.headless and _same_scene():
		_check("After screenshot", _capture("after.png"), "Final game viewport")
	if request.resize:
		result.layouts = []
		result.windowSize = Report.coordinates(root.size)
		result.viewportSize = Report.coordinates(root.get_visible_rect().size)
		if _same_scene() and result.frames == result.requestedFrames and Time.get_ticks_usec() - begin < 30000000:
			await _compare_ui(requested, begin)
		else:
			_check("UI comparison", false, "Playtest stopped before the resize.")
	_finish()


func _layout(requested: Vector2i, label: String, screenshot: String) -> void:
	var row := Metrics.layout(current_scene, root, requested, args[9])
	if not result.headless and not result.screenshots.is_empty() and result.screenshots.back().path == screenshot:
		row.screenshot = screenshot
	result.layouts.append(row)
	var summary := "%s window, %s viewport, %d controls" % [row.windowSize, row.viewportSize, row.controls]
	_check("UI " + label, row.windowSize == row.requestedSize and not row.has("error"), row.get("error", summary))
	if row.has("required"):
		_check("Control bounds " + label, row.required.state == "inside", args[9] + " · " + row.required.state)


func _compare_ui(first_size: Vector2i, begin: int) -> void:
	_layout(first_size, args[2], "after.png")
	var parts := args[8].split("x")
	var second := Vector2i(int(parts[0]), int(parts[1]))
	root.size = second
	var settled := 0
	for i in 12:
		await process_frame
		if not _same_scene() or Time.get_ticks_usec() - begin >= 30000000:
			_check("UI comparison", false, "Scene changed or time budget exhausted.")
			return
		settled = settled + 1 if root.size == second else 0
		if settled >= 4:
			break
	_check("UI resize", settled >= 4, "%d consecutive frames at %s" % [settled, args[8]])
	if not result.headless:
		_check("Layout screenshot", _capture("layout.png"), "Resized game viewport")
	_layout(second, args[8], "layout.png")


func _finish() -> void:
	_release()
	if video:
		var complete: bool = _same_scene() and result.frames == result.requestedFrames \
			and video.frames.size() * Video.STRIDE == result.requestedFrames \
			and result.elapsedMs <= Video.MAX_MS and video.error.is_empty()
		var duration := mini(Video.MAX_MS, ceili(result.get("elapsedMs", 0.0)))
		if not video.error.is_empty() and video.frames.size() >= 2:
			# Do not stretch a partial recording over the rest of the game.
			duration = mini(duration, video.frames.back().elapsedMs + 1)
		var receipt := output.save_video(video, duration, complete)
		var detail := video.error
		if not receipt.is_empty():
			result.video = receipt
			if detail.is_empty():
				detail = "%d viewport frames in playtest.webm" % video.frames.size()
		elif detail.is_empty():
			detail = "Could not capture or save enough viewport frames."
		_check("Video recording", complete and not receipt.is_empty(), detail)
	if not result.has("windowSize"):
		result.windowSize = Report.coordinates(root.size)
		result.viewportSize = Report.coordinates(root.get_visible_rect().size)
	result.nodeCount = get_node_count()
	_check("Window size", result.windowSize == result.requestedSize, "Requested %s" % args[2])
	_check("Saved scene unchanged", FileAccess.get_sha256(args[0]) == args[1], args[0])
	var snapshot := Report.capture(current_scene) if _same_scene() else {}
	var report := {"format":"agent-scene/1","engine":"godot","version":Engine.get_version_info().string,
		"scene":args[0],"nodes":[],"totals":{"nodes":0},"validation":{"ok":false,"issues":[]}}
	if snapshot.has("report"):
		report = snapshot.report
		for node in report.nodes:
			node.editable = false
	else:
		_check("Final inspection", false, snapshot.get("error", "No matching scene."))
	OS.remove_logger(counter)
	result.errorCount = counter.errors
	result.warningCount = counter.warnings
	result.errors = counter.locations
	_check("Runtime errors", counter.errors == 0, "%d errors, %d warnings" % [counter.errors, counter.warnings])
	for check in result.checks:
		if not check.ok:
			report.validation.ok = false
			report.validation.issues.append({"severity":"error","path":".","message":check.name + " · " + check.detail})
	result.status = "passed" if report.validation.ok else "failed"
	report.frame = Engine.get_process_frames()
	report.playtest = result
	if not output.save_report(report):
		printerr("Could not save the playtest report.")
		quit(2)
		return
	print("Playtest ", result.status, " · ", output.folder, "/report.json")
	quit(0 if report.validation.ok else 1)
