# MIT License
#
# Copyright (c) 2026 RakkenTi
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the "Software"), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in all
# copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
# SOFTWARE.

@tool
extends EditorPlugin

const Report = preload("scene_report.gd")
const PlaytestPanel = preload("playtest_panel.gd")

var dock: EditorDock
var status: Label
var inspect_button: Button
var export_button: Button
var review_button: Button
var tree: Tree
var input: TextEdit
var file_dialog: EditorFileDialog
var confirmation: ConfirmationDialog
var snapshot := {}
var pending := ""
var playtest: ConfirmationDialog


func _enter_tree() -> void:
	dock = EditorDock.new()
	dock.title = "Agent Scene"
	dock.layout_key = "AgentScene"
	dock.default_slot = EditorDock.DOCK_SLOT_RIGHT_BL
	var column := VBoxContainer.new()
	dock.add_child(column)
	inspect_button = _button(column, "Inspect open scene", _inspect)
	status = Label.new()
	status.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
	column.add_child(status)
	tree = Tree.new()
	tree.size_flags_vertical = Control.SIZE_EXPAND_FILL
	tree.custom_minimum_size.y = 96
	tree.tooltip_text = "Double-click a node or press Enter to select it in the scene editor."
	tree.item_activated.connect(_select_inspected_node)
	column.add_child(tree)
	export_button = _button(column, "Export JSON…", _export)
	input = TextEdit.new()
	input.placeholder_text = "Paste an agent-scene-edit/1 proposal"
	input.wrap_mode = TextEdit.LINE_WRAPPING_BOUNDARY
	input.custom_minimum_size.y = 90
	input.text_changed.connect(func(): pending = "")
	column.add_child(input)
	review_button = _button(column, "Review position change…", _review)
	playtest = PlaytestPanel.new()
	dock.add_child(playtest)
	playtest.install(column)
	file_dialog = EditorFileDialog.new()
	file_dialog.file_mode = EditorFileDialog.FILE_MODE_SAVE_FILE
	file_dialog.access = EditorFileDialog.ACCESS_FILESYSTEM
	file_dialog.add_filter("*.json", "Scene report")
	file_dialog.file_selected.connect(_write)
	dock.add_child(file_dialog)
	confirmation = ConfirmationDialog.new()
	confirmation.title = "Review local position"
	confirmation.ok_button_text = "Apply position"
	confirmation.confirmed.connect(_apply)
	confirmation.canceled.connect(func(): pending = "")
	dock.add_child(confirmation)
	add_dock(dock)
	add_to_group("agent_scene_editor")
	scene_changed.connect(_reset)
	_reset()


func _exit_tree() -> void:
	remove_dock(dock)
	dock.queue_free()


func _button(container: Control, title: String, action: Callable) -> Button:
	var button := Button.new()
	button.text = title
	button.pressed.connect(action)
	container.add_child(button)
	return button


func _reset(_root: Node = null) -> void:
	pending = ""
	snapshot = {}
	tree.clear()
	export_button.disabled = true
	review_button.disabled = true
	status.text = "Inspect a saved scene to review its current state."


func _inspect() -> void:
	_reset()
	var result := Report.capture(EditorInterface.get_edited_scene_root())
	if result.has("error"):
		status.text = result.error
		return
	snapshot = result
	var report: Dictionary = snapshot.report
	var items := {}
	for row in report.nodes:
		var item := tree.create_item(items.get(row.parent))
		items[row.path] = item
		item.set_metadata(0, row.path)
		item.set_text(0, "%s · %s" % [row.name, row.type])
		var details := [row.path, "Position editable" if row.editable else "Inspect only"]
		if row.has("position"):
			details.append("Local %s · World %s" % [row.position, row.worldPosition])
		details.append_array(row.scripts)
		details.append_array(row.resources)
		item.set_tooltip_text(0, "\n".join(details))
	for issue in report.validation.issues:
		var item: TreeItem = items[issue.path]
		item.set_text(0, item.get_text(0) + " · " + issue.message)
	status.text = "%s\n%d nodes · %d issues" % [report.scene, report.totals.nodes, report.validation.issues.size()]
	export_button.disabled = false
	review_button.disabled = not report.validation.ok


func _select_inspected_node() -> void:
	var item := tree.get_selected()
	if not item or not _current():
		return
	var path: String = item.get_metadata(0)
	var node := instance_from_id(snapshot.ids[path]) as Node
	if not node or node.is_queued_for_deletion():
		return
	var selection := EditorInterface.get_selection()
	selection.clear()
	selection.add_node(node)
	status.text = "Selected %s · %s" % [path, node.get_class()]


func _current() -> bool:
	var live := Report.capture(EditorInterface.get_edited_scene_root())
	if snapshot.is_empty() or live.has("error") or live.digest != snapshot.digest or live.ids != snapshot.ids:
		_reset()
		status.text = "Scene changed. Inspect again."
		return false
	return true


func _export() -> void:
	if _current():
		file_dialog.current_file = "scene.json"
		file_dialog.popup_centered_ratio(0.7)


func _write(path: String) -> void:
	if not _current():
		return
	var parent := DirAccess.open(path.get_base_dir())
	if not parent or not path.is_absolute_path() or path.get_extension().to_lower() != "json" \
			or FileAccess.file_exists(path) or parent.is_link(path.get_file()):
		status.text = "Choose a new JSON file."
		return
	var file := FileAccess.open(path, FileAccess.WRITE)
	if not file:
		status.text = "Could not create report."
		return
	file.store_buffer(snapshot.text.to_utf8_buffer())
	file.flush()
	status.text = "Exported scene report." if file.get_error() == OK else "Report write failed."
	file.close()


func _review() -> void:
	pending = ""
	if not _current():
		return
	var change := Report.proposal(input.text, snapshot)
	if change.has("error"):
		status.text = change.error
		return
	pending = input.text
	confirmation.dialog_text = "%s\nTarget %s (%s)\nFrom %s\nTo %s\n\nApplies one undoable edit without saving." % [
		snapshot.report.scene, change.path, change.target.get_class(),
		JSON.stringify(Report.coordinates(change.before), "", true, true),
		JSON.stringify(Report.coordinates(change.after), "", true, true)]
	confirmation.popup_centered()


func _apply() -> void:
	if pending.is_empty() or pending != input.text or not _current():
		return
	var change := Report.proposal(pending, snapshot)
	pending = ""
	if change.has("error"):
		status.text = change.error
		return
	var history := get_undo_redo()
	history.create_action("Set local position", UndoRedo.MERGE_DISABLE, change.target)
	history.add_do_property(change.target, &"position", change.after)
	history.add_undo_property(change.target, &"position", change.before)
	history.commit_action()
	_reset()
	status.text = "Position applied. Undo in the scene editor or save when ready."
