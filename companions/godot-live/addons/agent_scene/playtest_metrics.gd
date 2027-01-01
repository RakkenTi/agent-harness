extends RefCounted

const Report = preload("scene_report.gd")
const MAX_ISSUES := 16


# Native monitors update on Godot's own schedule. Unavailable measurements
# are omitted rather than derived from the requested frame rate.
static func sample(tree: SceneTree, elapsed_us: int, headless: bool) -> Dictionary:
	var row := {"frame":Engine.get_process_frames(), "elapsedMs":elapsed_us / 1000.0,
		"nodeCount":tree.get_node_count(), "objects":int(Performance.get_monitor(Performance.OBJECT_COUNT))}
	var memory := Performance.get_monitor(Performance.MEMORY_STATIC)
	if memory > 0:
		row.staticMemoryBytes = int(memory)
	var process := Performance.get_monitor(Performance.TIME_PROCESS)
	if process > 0:
		row.processMs = process * 1000.0
	var physics := Performance.get_monitor(Performance.TIME_PHYSICS_PROCESS)
	if physics > 0:
		row.physicsMs = physics * 1000.0
	if not headless and Engine.get_frames_drawn() > 0:
		row.drawCalls = int(Performance.get_monitor(Performance.RENDER_TOTAL_DRAW_CALLS_IN_FRAME))
		row.primitives = int(Performance.get_monitor(Performance.RENDER_TOTAL_PRIMITIVES_IN_FRAME))
		row.drawnFrames = Engine.get_frames_drawn()
	return row


static func summarize(result: Dictionary, intervals: PackedInt64Array) -> void:
	var sorted := intervals.duplicate()
	sorted.sort()
	for p in [50, 95, 99]:
		result["p%dFrameMs" % p] = sorted[ceili(sorted.size() * p / 100.0) - 1] / 1000.0
	result.frameIntervalsUs = intervals


static func _inspect_control(control: Control, path: String, viewport: Rect2) -> Dictionary:
	var item := {"path":path, "state":"hidden"}
	if not control.is_visible_in_tree():
		return item
	var transform := control.get_global_transform_with_canvas()
	item.state = "invalid"
	if not transform.is_finite() or not control.size.is_finite() or is_zero_approx(transform.determinant()):
		return item
	var rect := Rect2(Vector2.ZERO, control.size)
	var bounds := transform * rect
	if not bounds.is_finite():
		return item
	item.bounds = [bounds.position.x, bounds.position.y, bounds.size.x, bounds.size.y]
	if not rect.has_area():
		item.state = "empty"
	elif not viewport.encloses(bounds):
		item.state = "outside" if not viewport.intersects(bounds) else "partial"
	else:
		item.state = "inside"
		# Transform the child directly into each clipping parent's local space
		# so rotated and scaled parents use their actual clip rectangle.
		var child: CanvasItem = control
		while child and not child.is_set_as_top_level():
			var parent := child.get_parent() as CanvasItem
			if parent is Control and parent.clip_contents:
				var clip: Transform2D = parent.get_global_transform_with_canvas()
				if not clip.is_finite() or is_zero_approx(clip.determinant()) \
						or not Rect2(Vector2.ZERO, parent.size).encloses((clip.affine_inverse() * transform) * rect):
					item.state = "clipped"
					break
			child = parent
	return item


static func layout(scene: Node, window: Window, requested: Vector2i, target: String) -> Dictionary:
	var viewport := window.get_visible_rect()
	var row := {"frame":Engine.get_process_frames(), "requestedSize":Report.coordinates(requested),
		"windowSize":Report.coordinates(window.size), "viewportSize":Report.coordinates(viewport.size),
		"counts":{}, "controls":0, "issues":[], "otherViewports":0}
	if target != "-":
		row.required = {"path":target, "state":"missing"}
	var snapshot := Report.capture(scene)
	if snapshot.has("error"):
		row.error = snapshot.error
		return row
	for path in snapshot.ids:
		var node := instance_from_id(snapshot.ids[path]) as Control
		if not node:
			continue
		if node.get_viewport() != window:
			row.otherViewports += 1
			continue
		var item := _inspect_control(node, path, viewport)
		row.controls += 1
		row.counts[item.state] = row.counts.get(item.state, 0) + 1
		if path == target:
			row.required = item
		if item.state not in ["inside", "hidden"] and row.issues.size() < MAX_ISSUES:
			row.issues.append(item)
	return row
