extends SceneTree

const Bridge = preload("res://addons/agent_scene/plugin.gd")
const Report = preload("res://addons/agent_scene/scene_report.gd")

func _initialize() -> void:
	call_deferred("_verify")

func _verify() -> void:
	var plugin: Script = Bridge
	if not plugin.can_instantiate() or not plugin.is_tool():
		quit(2)
		return
	var scene := Node3D.new()
	scene.name = "BridgeFixture"
	scene.scene_file_path = "res://fixture.tscn"
	root.add_child(scene)
	var sample := Report.capture(scene)
	if not sample.has("report") or sample.report.format != "agent-scene/1" \
			or sample.report.engine != "godot" or not sample.report.validation.ok \
			or sample.report.nodes.size() != 1 or sample.report.nodes[0].name != "BridgeFixture":
		quit(3)
		return
	var output := FileAccess.open("res://bridge-check.txt", FileAccess.WRITE)
	if output == null:
		quit(4)
		return
	output.store_string("godot-bridge-ok")
	output.close()
	quit(0)
