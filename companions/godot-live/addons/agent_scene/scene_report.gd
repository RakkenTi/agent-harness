@tool
extends RefCounted

const NODE_LIMIT := 1024
const BYTE_LIMIT := 1048576
const POSITION_LIMIT := 100000.0


static func coordinates(v: Variant) -> Array:
	if v is Vector2 or v is Vector2i:
		return [v.x, v.y]
	return [v.x, v.y, v.z]


static func _reference(path: String, paths: Array) -> void:
	if path.begins_with("res://") and not path.contains("..") and path not in paths:
		paths.append(path)


# Query only built-in resource properties. Do not enumerate custom properties,
# read referenced files, stringify objects, or call a project script.
static func _resources(node: Node, row: Dictionary) -> void:
	var script := node.get_script() as Script
	if script != null:
		_reference(script.resource_path, row.scripts)
	_reference(node.scene_file_path, row.resources)
	for field in ClassDB.class_get_property_list(node.get_class()):
		if field.type != TYPE_OBJECT or not (field.usage & PROPERTY_USAGE_STORAGE):
			continue
		if field.name == &"script":
			continue
		var resource := ClassDB.class_get_property(node, field.name) as Resource
		if resource != null:
			_reference(resource.resource_path, row.resources)
	row.resources.sort()


static func _inspect(node: Node, root: Node, path: String, parent: Variant, validation: Dictionary) -> Dictionary:
	var row := {"path": path, "parent": parent, "type": node.get_class(), "name": str(node.name),
		"scripts": [], "resources": [], "editable": false}
	_resources(node, row)
	if node == root:
		row.resources.erase(root.scene_file_path)
	if not (node is Node2D or node is Node3D or node is Control):
		return row
	var transform: Variant = node.get_transform()
	var position: Variant = node.position
	var world: Variant = node.global_position
	var rotation: Variant = node.rotation
	var scale: Variant = node.scale
	var valid_angle: bool = rotation.is_finite() if node is Node3D else is_finite(rotation)
	if not (transform.is_finite() and position.is_finite() and world.is_finite() and valid_angle and scale.is_finite()):
		validation.ok = false
		validation.issues.append({"severity":"error","path":path,"message":"Non-finite transform."})
		return row
	row.position = coordinates(position)
	row.worldPosition = coordinates(world)
	row.rotation = coordinates(rotation) if node is Node3D else [rotation]
	row.scale = coordinates(scale)
	if node is Node3D:
		row.basis = [coordinates(transform.basis.x), coordinates(transform.basis.y), coordinates(transform.basis.z)]
	else:
		row.basis = [coordinates(transform.x), coordinates(transform.y)]
	if is_zero_approx(scale.x) or is_zero_approx(scale.y) or (node is Node3D and is_zero_approx(scale.z)):
		validation.issues.append({"severity":"warning","path":path,"message":"A scale axis is collapsed."})
	# Container layouts, instanced subtrees and scripted targets are inspect-only.
	row.editable = (node is Node2D or node is Node3D) and node.get_script() == null \
		and (node == root or (node.owner == root and node.scene_file_path.is_empty())) \
		and not node.has_meta("_edit_lock_") and not node.is_queued_for_deletion()
	return row


static func capture(root: Node) -> Dictionary:
	if not is_instance_valid(root) or not root.is_inside_tree() or root.is_queued_for_deletion() \
			or not root.scene_file_path.begins_with("res://"):
		return {"error":"Open a saved project scene first."}
	var nodes := []
	var identities := {}
	var validation := {"ok":true,"issues":[]}
	var queue := [root]
	var estimate := 0
	while not queue.is_empty():
		var node: Node = queue.pop_back()
		var path := str(root.get_path_to(node))
		var parent: Variant = null if node == root else str(root.get_path_to(node.get_parent()))
		if path.length() > 1024 or identities.has(path):
			return {"error":"A scene path is too long or ambiguous."}
		identities[path] = node.get_instance_id()
		var row := _inspect(node, root, path, parent, validation)
		estimate += JSON.stringify(row).length()
		if estimate > BYTE_LIMIT or nodes.size() + queue.size() + node.get_child_count() >= NODE_LIMIT:
			return {"error":"Use a smaller scene. The limit is 1024 nodes and 1 MiB."}
		nodes.append(row)
		for index in range(node.get_child_count() - 1, -1, -1):
			queue.append(node.get_child(index))
	var report := {"format":"agent-scene/1","engine":"godot","version":Engine.get_version_info().string,
		"scene":root.scene_file_path,"frame":0,"nodes":nodes,"totals":{"nodes":nodes.size()},"validation":validation}
	var text := JSON.stringify(report, "", true, true)
	if text.to_utf8_buffer().size() > BYTE_LIMIT:
		return {"error":"The inspection exceeds 1 MiB."}
	return {"report":report,"text":text,"digest":text.sha256_text(),"ids":identities}


# Return a typed target and position only. No input is used as a NodePath,
# property name, resource path, script, expression or command.
static func proposal(raw: String, snapshot: Dictionary) -> Dictionary:
	if not snapshot.has("report") or not snapshot.report.validation.ok:
		return {"error":"Inspect a valid scene before reviewing a change."}
	if raw.to_utf8_buffer().size() > 8192:
		return {"error":"The proposal exceeds 8 KiB."}
	var data: Variant = JSON.parse_string(raw)
	if not data is Dictionary or data.size() != 6 or not data.get("edits") is Array or data.edits.size() != 1:
		return {"error":"Use one Godot position change for this exact inspection."}
	var expected := {"format":"agent-scene-edit/1","engine":"godot","version":snapshot.report.version,
		"scene":snapshot.report.scene,"sourceSha256":snapshot.digest}
	for field in expected:
		if not data.get(field) is String or data[field] != expected[field]:
			return {"error":"This proposal does not match the inspection."}
	var edit: Variant = data.edits[0]
	if not edit is Dictionary or edit.size() != 3 or not edit.get("op") is String or edit.op != "position" \
			or not edit.get("target") is String or not edit.get("value") is Array:
		return {"error":"Only a position with a target and a numeric vector is supported."}
	for row in snapshot.report.nodes:
		if edit.target != row.path:
			continue
		if not row.editable or edit.value.size() != row.position.size():
			return {"error":"Target is read-only or its coordinate count differs."}
		for v in edit.value:
			if typeof(v) not in [TYPE_INT, TYPE_FLOAT] or not is_finite(v) or absf(v) > POSITION_LIMIT:
				return {"error":"Each coordinate must be a finite number from -100000 to 100000."}
		var value: Variant = Vector2(edit.value[0],edit.value[1])
		if edit.value.size() == 3:
			value = Vector3(edit.value[0],edit.value[1],edit.value[2])
		var target := instance_from_id(snapshot.ids[row.path]) as Node
		if target == null or target.position == value:
			return {"error":"The target is gone or its position is unchanged."}
		return {"target":target,"path":row.path,"before":target.position,"after":value}
	return {"error":"This inspection has no matching target."}
