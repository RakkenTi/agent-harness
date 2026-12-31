extends Node3D

# An original coastal field with turning rotors, animated water and shadowed
# platforms. Only the camera, phase and rotor poses change during measurement.
const ROWS := 5
const COLUMNS := 6
const STONES := 36
const HUB := 11.6
const SEA_LEVEL := 0.0

var rotors: Array[Node3D] = []
var camera := Camera3D.new()
var water := ShaderMaterial.new()
var lights := StandardMaterial3D.new()
var materials := {}
var pulses := 0


func paint(tint: String) -> StandardMaterial3D:
    if not materials.has(tint):
        var material := StandardMaterial3D.new()
        material.albedo_color = Color(tint)
        material.roughness = 0.55
        materials[tint] = material
    return materials[tint]


func part(node: Node3D, mesh: Mesh, position_in_parent: Vector3, tint: String) -> MeshInstance3D:
    var instance := MeshInstance3D.new()
    instance.mesh = mesh
    instance.material_override = paint(tint)
    instance.position = position_in_parent
    node.add_child(instance)
    return instance


func cylinder(node: Node3D, at: Vector3, length: float, wide: float, narrow: float, tint: String) -> MeshInstance3D:
    var shape := CylinderMesh.new()
    shape.top_radius = narrow
    shape.bottom_radius = wide
    shape.height = length
    shape.radial_segments = 24
    shape.rings = 1
    return part(node, shape, at, tint)


func box(node: Node3D, at: Vector3, size: Vector3, tint: String) -> MeshInstance3D:
    var shape := BoxMesh.new()
    shape.size = size
    return part(node, shape, at, tint)


func turbine(at: Vector3, heading: float) -> void:
    var tower := Node3D.new()
    tower.position = at
    tower.rotation.y = heading
    add_child(tower)
    cylinder(tower, Vector3(0,0.18,0), 2.15, 1.84, 1.48, "465666")
    cylinder(tower, Vector3(0,1.26,0), 0.3, 1.52, 1.52, "ffc164")
    cylinder(tower, Vector3(0,1.52,0), 0.22, 1.58, 1.58, "243645")
    cylinder(tower, Vector3(0,6.42,0), 10.2, 0.54, 0.27, "e3dfcf")
    cylinder(tower, Vector3(0,2.07,0), 1.04, 0.59, 0.52, "ce5531")
    for step in 10:
        var rung_angle := TAU * float(step) / 10.0
        var foot := Vector3(cos(rung_angle)*1.38,1.96,sin(rung_angle)*1.38)
        cylinder(tower, foot, 0.76, 0.036, 0.036, "ffc164")
        var rail := box(tower, foot*Vector3(0.904,1.0,0.904)+Vector3.UP*0.37, Vector3(0.062,0.062,0.864), "ffc164")
        rail.rotate_y(-rung_angle)
    box(tower, Vector3(0,HUB,-0.32), Vector3(0.98,0.79,2.26), "e3dfcf")
    box(tower, Vector3(0,HUB,-1.28), Vector3(1,0.8,0.27), "ca5030")
    var bulb := cylinder(tower, Vector3(0,HUB+0.51,-1.19), 0.19, 0.11, 0.09, "ff6839")
    bulb.material_override = lights

    var nacelle := Node3D.new()
    tower.add_child(nacelle)
    nacelle.position = Vector3(0,HUB,0.92)
    nacelle.rotation.x = -0.08
    var rotor := Node3D.new()
    nacelle.add_child(rotor)
    rotors.append(rotor)
    var hub := cylinder(rotor, Vector3(0,0,0.22), 0.84, 0.56, 0.17, "d14a2e")
    hub.rotation.x = PI*0.5
    for blade_index in 3:
        var blade := Node3D.new()
        blade.rotation.z = TAU*blade_index/3.0
        rotor.add_child(blade)
        var shoulder := cylinder(blade, Vector3(0,0.98,0), 1.26, 0.14, 0.38, "e7ebf0")
        shoulder.scale.z = 0.45
        var wing := cylinder(blade, Vector3(0.10,3.8,0), 4.42, 0.38, 0.108, "e7ebf0")
        wing.scale.z = 0.24
        wing.rotation = Vector3(0,-0.18,-0.045)
        var tip := cylinder(blade, Vector3(0.216,6.23,0), 0.49, 0.109, 0.065, "ee5c25")
        tip.scale.z = 0.30
        tip.rotation.z = -0.061


func ocean() -> void:
    var waves := Shader.new()
    waves.code = """
shader_type spatial;
uniform float phase = 0.0;
varying float swell;
void vertex(){
    vec2 p = VERTEX.xz;
    float a = p.x*0.54 + p.y*0.81 + phase;
    float b = p.y*1.23 - p.x*0.35 + phase*1.7;
    swell = 0.17*sin(a) + 0.08*sin(b);
    VERTEX.y += swell;
    NORMAL = normalize(vec3(-0.092*cos(a)+0.028*cos(b),1.0,-0.138*cos(a)-0.098*cos(b)));
}
void fragment(){
    float glint = smoothstep(0.17,0.25,swell);
    ALBEDO = mix(vec3(0.012,0.134,0.171),vec3(0.23,0.57,0.56),0.19+glint*0.48);
    ROUGHNESS = 0.32;
    METALLIC = 0.16;
}
"""
    water.shader = waves
    var sea := PlaneMesh.new()
    sea.size = Vector2(320,360)
    sea.subdivide_width = 208
    sea.subdivide_depth = 200
    var surface := part(self,sea,Vector3(0,SEA_LEVEL,-65),"136977")
    surface.material_override = water
    surface.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF


func atmosphere() -> void:
    var sky_material := ProceduralSkyMaterial.new()
    sky_material.sky_top_color = Color("4275a1")
    sky_material.sky_horizon_color = Color("e8cebf")
    sky_material.ground_horizon_color = Color("e8cebf")
    sky_material.ground_bottom_color = Color("345576")
    sky_material.sky_curve = 0.21
    var weather := Environment.new()
    weather.background_mode = Environment.BG_SKY
    weather.sky = Sky.new()
    weather.sky.sky_material = sky_material
    weather.ambient_light_source = Environment.AMBIENT_SOURCE_COLOR
    weather.ambient_light_color = Color("8da3c2")
    weather.ambient_light_energy = 0.52
    weather.tonemap_mode = Environment.TONE_MAPPER_ACES
    weather.tonemap_exposure = 0.87
    weather.fog_enabled = true
    weather.fog_light_color = Color("94b7cc")
    weather.fog_density = 0.00165
    weather.fog_sky_affect = 0.12
    var world := WorldEnvironment.new()
    world.environment = weather
    add_child(world)
    var sun := DirectionalLight3D.new()
    sun.rotation_degrees = Vector3(-21.0,-27.0,0.0)
    sun.light_color = Color("ffe0b0")
    sun.light_energy = 0.92
    sun.shadow_enabled = true
    sun.directional_shadow_max_distance = 92.0
    add_child(sun)


func _ready() -> void:
    atmosphere()
    ocean()
    lights.albedo_color = Color("fe4718")
    lights.emission_enabled = true
    lights.emission = Color("ff3608")
    var rock := CylinderMesh.new()
    rock.radial_segments = 6
    rock.rings = 0
    rock.bottom_radius = 0.92
    rock.top_radius = 0.68
    rock.height = 1.0
    var stones := MultiMesh.new()
    stones.transform_format = MultiMesh.TRANSFORM_3D
    stones.mesh = rock
    stones.instance_count = ROWS*COLUMNS*STONES
    var rng := RandomNumberGenerator.new()
    rng.seed = 3610
    for row in ROWS:
        for col in COLUMNS:
            var site := Vector3(-5.0+(col-2)*18.0+(row%2)*8,0,-20.0*row+1.7*(col%2))
            turbine(site,rng.randf_range(0.31,0.52))
            for i in STONES:
                var angle := TAU*float(i)/STONES
                var size := rng.randf_range(0.38,1.13)
                var radius := rng.randf_range(1.6,3.22)
                var pos := site + Vector3(radius*cos(angle),-0.12,radius*sin(angle))
                var basis := Basis(Vector3.UP,angle).scaled(Vector3(size,size*1.23,size))
                stones.set_instance_transform((row*COLUMNS+col)*STONES+i,Transform3D(basis,pos))
    var barrier := MultiMeshInstance3D.new()
    barrier.multimesh = stones
    barrier.material_override = paint("414753")
    add_child(barrier)
    camera.fov = 51.0
    add_child(camera)
    camera.current = true


func _physics_process(_delta:float) -> void:
    pulses += 1


func agent_probe(frame:int) -> Dictionary:
    var time := frame/60.0
    water.set_shader_parameter("phase",time)
    camera.position=Vector3(8.4+sin(time*0.35)*4.0,9.5+cos(time*0.36),27.5-time*0.62)
    camera.look_at(Vector3(0,9.0,-7.0))
    lights.emission_energy_multiplier = 3.8 if frame%64<8 else 0.1
    for i in rotors.size():
        rotors[i].rotation.z = i*1.7 - time*(1.1+0.06*(i%5))
    return {"physics":pulses,"angle":rotors[0].rotation.z,"assertions":{
        "complete_array":rotors.size()==ROWS*COLUMNS,
        "camera":camera.current and camera.is_position_in_frustum(rotors[2].global_position),
        "rotor_clearance":rotors[2].global_position.y-6.5>3.8,
    }}
