@tool
extends ConfirmationDialog

const Options = preload("playtest_options.gd")
const Report = preload("scene_report.gd")

var setup := Button.new()
var result_path := LineEdit.new()
var review := Button.new()
var viewer := preload("playtest_review.gd").new()
var last_args := PackedStringArray()
var status := Label.new()
var sizes := OptionButton.new()
var compare := OptionButton.new()
var controls := OptionButton.new()
var actions := OptionButton.new()
var follow_up := OptionButton.new()
var targets := OptionButton.new()
var lengths := OptionButton.new()
var video := CheckBox.new()
var poll := Timer.new()
var session := {}
var pid := -1
var folder := ""


func install(column: VBoxContainer) -> void:
	setup.text = "Playtest saved scene…"
	setup.pressed.connect(_present)
	column.add_child(setup)
	status.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	status.hide()
	column.add_child(status)
	result_path.editable = false
	result_path.hide()
	result_path.tooltip_text = "Copy this folder path to open the local report, screenshots and optional video."
	column.add_child(result_path)
	review.text = "Review last playtest…"
	review.hide()
	review.pressed.connect(func():
		if not viewer.present(last_args):
			_message("Could not verify the local report for this scene. Check the run folder."))
	column.add_child(review)
	get_parent().add_child(viewer)
	title = "Review local playtest"
	ok_button_text = "Run saved scene"
	confirmed.connect(_launch)
	canceled.connect(func(): session.clear())
	var form := VBoxContainer.new()
	add_child(form)
	var warning := Label.new()
	warning.text = "Only run trusted projects. This starts a separate game with project scripts,\n" \
		+ "autoloads and normal save permissions. It may change game data.\n" \
		+ "Records game screenshots and a local report. Close the game to stop early."
	form.add_child(warning)
	var fields := GridContainer.new()
	fields.columns = 2
	form.add_child(fields)
	for pair in [["Window size", sizes], ["Play for", lengths], ["Press for 15 frames", actions],
			["At frame 30, press for 15", follow_up], ["Require movement", targets], ["Then check UI at", compare],
			["Require visible bounds", controls]]:
		var label := Label.new()
		label.text = pair[0]
		fields.add_child(label)
		pair[1].custom_minimum_size.x = 240
		pair[1].fit_to_longest_item = false
		fields.add_child(pair[1])
	actions.item_selected.connect(func(_index: int):
		follow_up.select(0)
		follow_up.disabled = actions.selected == 0)
	follow_up.tooltip_text = "Optional second project action after a 15-frame gap. Both presses stay in this game."
	compare.add_item("No resize")
	compare.item_selected.connect(func(index: int): controls.disabled = index == 0)
	compare.tooltip_text = "Resize this game once after play. Allow up to 12 extra frames for layout."
	controls.tooltip_text = "Require the control to be visible, non-empty and within bounds at both sizes."
	for size in Options.SIZES:
		sizes.add_item(size)
		compare.add_item(size)
	for count in Options.LENGTHS:
		lengths.add_item("%d frames" % count)
	video.text = "Record silent WebM · every sixth frame · up to 640 px and 16 MiB"
	video.tooltip_text = "Records only the game viewport. Capture can affect frame timings."
	video.disabled = DisplayServer.get_name() == "headless"
	if video.disabled:
		video.text = "Video unavailable in headless mode"
	form.add_child(video)
	poll.wait_time = 0.5
	poll.timeout.connect(_watch)
	add_child(poll)


func _message(text: String) -> void:
	status.text = text
	status.show()


func _present() -> void:
	session.clear()
	if pid > 0:
		return
	var root := EditorInterface.get_edited_scene_root()
	var snapshot := Report.capture(root)
	if snapshot.has("error"):
		_message(snapshot.error)
		return
	var scene: String = snapshot.report.scene
	if not Options.valid_scene(scene) or scene in EditorInterface.get_unsaved_scenes():
		_message("Save a .tscn scene first. Use letters, numbers, spaces, underscores and hyphens.")
		return
	var digest := FileAccess.get_sha256(scene)
	if digest.is_empty():
		_message("Could not read the saved scene.")
		return
	actions.clear()
	actions.add_item("No simulated input")
	follow_up.clear()
	follow_up.add_item("No second action")
	follow_up.disabled = true
	for field in ProjectSettings.get_property_list():
		var key := str(field.name)
		if key.begins_with("input/") and Options.valid_name(key.trim_prefix("input/")):
			actions.add_item(key.trim_prefix("input/"))
			follow_up.add_item(key.trim_prefix("input/"))
	targets.clear()
	targets.add_item("No movement assertion")
	compare.select(0)
	controls.clear()
	controls.add_item("Report layout only")
	controls.disabled = true
	for row in snapshot.report.nodes:
		var node: Node = instance_from_id(snapshot.ids[row.path]) as Node
		if row.path != "." and not Options.valid_path(row.path):
			continue
		if node is Node2D or node is Node3D:
			targets.add_item(row.path)
		elif node is Control and node.get_viewport() == root.get_viewport():
			controls.add_item(row.path)
	video.button_pressed = false
	session = {"scene":scene, "digest":digest, "ids":snapshot.ids, "snapshot":snapshot.digest}
	dialog_text = scene
	popup_centered()


func _launch() -> void:
	if session.is_empty() or pid > 0:
		return
	var approved := session
	session = {}
	var snapshot := Report.capture(EditorInterface.get_edited_scene_root())
	if snapshot.has("error") or snapshot.digest != approved.snapshot or snapshot.ids != approved.ids \
			or approved.scene in EditorInterface.get_unsaved_scenes() \
			or FileAccess.get_sha256(approved.scene) != approved.digest:
		_message("Scene changed. Save and review the playtest again.")
		return
	var token := Crypto.new().generate_random_bytes(12).hex_encode()
	var args := PackedStringArray([approved.scene, approved.digest, Options.SIZES[sizes.selected],
		actions.get_item_text(actions.selected) if actions.selected > 0 else "-",
		targets.get_item_text(targets.selected) if targets.selected > 0 else "-",
		token, str(Options.LENGTHS[lengths.selected])])
	if compare.selected > 0:
		var secondary: String = Options.SIZES[compare.selected - 1]
		if secondary == args[2]:
			_message("Choose a different second size to compare the UI.")
			return
		args.append_array(PackedStringArray(["compare", secondary,
			controls.get_item_text(controls.selected) if controls.selected > 0 else "-"]))
	if follow_up.selected > 0 and not follow_up.disabled:
		args.append_array(PackedStringArray(["then", follow_up.get_item_text(follow_up.selected)]))
	if video.button_pressed and not video.disabled:
		args.append("webm")
	var command := Options.command(args)
	if command.is_empty():
		_message("Unsupported playtest options.")
		return
	if DisplayServer.get_name() == "headless":
		command.insert(0, "--headless")
	pid = OS.create_instance(command)
	if pid <= 0:
		_message("Godot could not start a separate game.")
		return
	setup.disabled = true
	review.hide()
	last_args = args
	folder = Options.directory(token)
	result_path.text = ProjectSettings.globalize_path(folder)
	result_path.show()
	_message("Playing %s at %s. Close the game to stop early." % [approved.scene, args[2]])
	poll.start()


func _watch() -> void:
	if OS.is_process_running(pid):
		return
	poll.stop()
	var code := OS.get_process_exit_code(pid)
	pid = -1
	setup.disabled = false
	review.visible = FileAccess.file_exists(folder.path_join("report.json"))
	if not FileAccess.file_exists(folder.path_join("report.json")):
		_message("Playtest stopped without a report. Check the game log and any partial screenshots.")
	elif code == 0:
		_message("Playtest finished. Choose Review last playtest to check the report and captured media.")
	elif code == 1:
		_message("Playtest failed. Open report.json for the failed checks.")
	else:
		_message("Playtest exited. Verify its result in report.json.")
