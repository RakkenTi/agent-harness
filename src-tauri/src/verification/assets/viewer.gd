extends Control

# Each viewport is transparent. Check its rendered pixels before compositing
# against the neutral page so that another asset cannot hide an empty tile.
var views: Array[SubViewport] = []
var rigs: Array[Node3D] = []
var ready_assets := true

func _ready() -> void:
    var items: Array = JSON.parse_string(FileAccess.get_file_as_string("res://gallery.json"))
    var area := get_viewport_rect().size
    var count := items.size()
    var cols := mini(count, ceili(sqrt(count * area.x / area.y)))
    var rows := ceili(float(count) / cols)
    var tile := Vector2i(floori(area.x / cols), floori(area.y / rows))
    for i in count:
        var view := SubViewport.new()
        view.size = tile
        view.render_target_update_mode = SubViewport.UPDATE_ALWAYS
        view.transparent_bg = true
        view.own_world_3d = true
        view.msaa_3d = Viewport.MSAA_2X
        add_child(view)
        views.append(view)
        var cell := TextureRect.new()
        cell.position = Vector2(i % cols, floori(float(i) / cols)) * Vector2(tile)
        cell.size = Vector2(tile)
        cell.texture = view.get_texture()
        add_child(cell)
        var entry: Dictionary = items[i]
        var data := load("res://" + str(entry.file))
        if data is Texture2D:
            var texture := data as Texture2D
            var image := Sprite2D.new()
            image.texture = texture
            image.position = Vector2(tile) * 0.5
            var zoom := minf(float(tile.x) / texture.get_width(), float(tile.y) / texture.get_height())
            image.scale = Vector2.ONE * (zoom * 0.82)
            view.add_child(image)
        else:
            ready_assets = _show_model(view, data) and ready_assets

func _geometry(item: Node, space: Transform3D, root: Node3D) -> void:
    var current := space
    if item is Node3D:
        current = space * (item as Node3D).transform
    if item is MeshInstance3D and (item as MeshInstance3D).mesh != null:
        var instance := MeshInstance3D.new()
        instance.mesh = (item as MeshInstance3D).mesh
        instance.transform = current
        root.add_child(instance)
    for child in item.get_children():
        _geometry(child, current, root)

func _show_model(view: SubViewport, item: Resource) -> bool:
    var rig := Node3D.new()
    view.add_child(rig)
    rigs.append(rig)
    var model := Node3D.new()
    rig.add_child(model)
    if item is Mesh:
        var instance := MeshInstance3D.new()
        instance.mesh = item
        model.add_child(instance)
    elif item is PackedScene:
        var imported := (item as PackedScene).instantiate()
        _geometry(imported, Transform3D.IDENTITY, model)
        imported.free()
    if model.get_child_count() == 0:
        return false
    var bounds := AABB()
    for node in model.get_children():
        var mesh := node as MeshInstance3D
        var box := mesh.transform * mesh.get_aabb()
        if mesh.mesh.get_surface_count() == 0 or not box.is_finite():
            return false
        bounds = bounds.merge(box) if mesh.get_index() else box
    var span := bounds.size.length()
    if span <= 0.000001 or not is_finite(span):
        return false
    model.position = -bounds.get_center()
    rig.scale = Vector3.ONE / span
    var camera := Camera3D.new()
    camera.projection = Camera3D.PROJECTION_ORTHOGONAL
    camera.size = 1.18 * maxf(1.0, float(view.size.y) / view.size.x)
    camera.position = Vector3(0, 0.55, 3.0)
    view.add_child(camera)
    camera.look_at(Vector3.ZERO)
    camera.make_current()
    for i in 3:
        var light := DirectionalLight3D.new()
        light.rotation_degrees = [Vector3(-40,-38,0), Vector3(-18,64,0), Vector3(35,174,0)][i]
        light.light_energy = [1.05,0.55,0.65][i]
        light.light_color = [Color(1.0,0.93,0.83),Color(0.65,0.8,1.0),Color(0.75,0.9,1.0)][i]
        view.add_child(light)
    return true

func _visible_pixels(view: SubViewport) -> bool:
    var image := view.get_texture().get_image()
    if image == null or image.is_empty():
        return false
    var visible := image.get_used_rect()
    return visible.size.x >= 3 and visible.size.y >= 3

func agent_probe(frame: int) -> Dictionary:
    for rig in rigs:
        rig.rotation_degrees = Vector3(-8, 22 + frame * 3.0, 0)
    var checks := {"resources loaded": ready_assets and not views.is_empty()}
    if frame in [5,17,33,47]:
        for i in views.size():
            checks["visible %d" % i] = _visible_pixels(views[i])
    return {"assertions": checks}
