extends SceneTree

var cfg: Dictionary
var peer: ENetMultiplayerPeer
var received := 0
var sent_action := false
var peer_action := false
var delivered_action := false
var peer_acknowledged := false
var other_seat := 0
var samples := []
var steps := []
var frames := []
var render_samples := []
var final_pixels := []
var input_events := []
var target: Node
var beginning: int

func _initialize() -> void:
    call_deferred("_exercise")

func _abort(message: String) -> void:
    push_error(message)
    quit(2)

# Work in reliable phases so the faster seat never needs the other side
# to keep a socket alive while it is encoding its final frames.
func _send(message: String) -> bool:
    if peer.get_connection_status() != MultiplayerPeer.CONNECTION_CONNECTED:
        return false
    peer.set_target_peer(other_seat if other_seat != 0 else 1)
    if peer.put_packet((cfg.token + ":" + message).to_utf8_buffer()) != OK:
        return false
    peer.host.flush()
    return true

func _poll_peer() -> bool:
    if peer.get_connection_status() == MultiplayerPeer.CONNECTION_DISCONNECTED:
        return false
    peer.poll()
    # poll() can close an ENet client after processing a disconnect.
    if peer.get_connection_status() == MultiplayerPeer.CONNECTION_DISCONNECTED:
        return false
    var host: bool = cfg.seat == "host"
    var expected := "guest" if host else "host"
    while peer.get_available_packet_count() > 0:
        var sender := peer.get_packet_peer()
        var payload := peer.get_packet().get_string_from_utf8()
        if (host and sender <= 1) or (not host and sender != 1):
            continue
        if other_seat == 0 and payload == cfg.token + ":" + expected:
            other_seat = sender
            received += 1
        elif other_seat == sender and payload == cfg.token + ":action" and not peer_action:
            peer_action = true
            received += 1
        elif other_seat == sender and payload == cfg.token + ":received" and sent_action:
            peer_acknowledged = true
    return true

func _transport() -> bool:
    peer = ENetMultiplayerPeer.new()
    peer.set_bind_ip("127.0.0.1")
    var host: bool = cfg.seat == "host"
    var code := peer.create_server(int(cfg.port),1) if host else peer.create_client("127.0.0.1",int(cfg.port))
    if code != OK:
        return false
    peer.transfer_mode = MultiplayerPeer.TRANSFER_MODE_RELIABLE
    if host:
        var signal_file := FileAccess.open(cfg.out + "/listening",FileAccess.WRITE)
        signal_file.store_string(str(cfg.port))
        signal_file.close()
    var limit := Time.get_ticks_msec() + 20000
    var sent := false
    while Time.get_ticks_msec() < limit:
        if not _poll_peer():
            return false
        # The host replies to the identified guest. Repeated greetings
        # cannot increase the packet count or stand in for an action.
        if not sent and (not host or other_seat != 0) and peer.get_connection_status() == MultiplayerPeer.CONNECTION_CONNECTED:
            if not _send(cfg.seat):
                return false
            sent = true
        if sent and other_seat != 0:
            return true
        OS.delay_msec(4)
    return false

func _exchange_action() -> bool:
    sent_action = _send("action")
    if not sent_action:
        return false
    var limit := Time.get_ticks_msec() + 15000
    while not peer_action:
        if Time.get_ticks_msec() >= limit or not _poll_peer():
            return false
        OS.delay_msec(2)
    if target.has_method(cfg.peer):
        target.call(cfg.peer, "guest" if cfg.seat == "host" else "host")
        delivered_action = true
    if not _send("received"):
        return false
    while not peer_acknowledged:
        if Time.get_ticks_msec() >= limit or not _poll_peer():
            return false
        OS.delay_msec(2)
    return true

func _press(pressed: bool, frame: int) -> void:
    var event := InputEventAction.new()
    event.action=cfg.action
    event.pressed=pressed
    Input.parse_input_event(event)
    input_events.append({"frame":frame,"pressed":pressed,"action":cfg.action})

func _exercise() -> void:
    cfg=JSON.parse_string(FileAccess.get_file_as_string("res://agent_probe_options.json"))
    if not str(cfg.action).is_empty() and not InputMap.has_action(cfg.action):
        return _abort("Requested input action does not exist")
    if cfg.seat!="solo" and not await _transport():
        return _abort("Loopback handshake timed out")
    var scene: String=cfg.scene
    if scene=="":
        scene=ProjectSettings.get_setting("application/run/main_scene","")
    if scene.is_empty() or change_scene_to_file(scene)!=OK:
        return _abort("The requested scene could not be opened")
    await scene_changed
    target=current_scene
    beginning=Time.get_ticks_usec()
    var prior:=beginning
    var count := int(cfg.frames)
    for frame in range(count):
        if not is_instance_valid(target):
            return _abort("Scene was replaced during the probe")
        if frame==10 or frame==22:
            if cfg.action!="":
                _press(frame==10,frame)
            if frame == 10 and peer and not _exchange_action():
                return _abort("Both seats must acknowledge the gameplay input")
        if target.has_method(cfg.probe):
            var sample: Variant=target.call(cfg.probe,frame)
            if sample is Dictionary:
                samples.append({"frame":frame,"readout":sample})
        await RenderingServer.frame_post_draw
        var stamp:=Time.get_ticks_usec()
        steps.append(stamp-prior)
        prior=stamp
        if cfg.performance and frame>=30 and frame%30==0:
            # The root texture's metadata includes the project's stretch transform.
            # Sample the client area here and read real pixels after the final timestamp.
            var size:=DisplayServer.window_get_size()
            var texture_size:=root.get_texture().get_size()
            render_samples.append({
                "frame":frame,"size":[size.x,size.y],"textureSize":[int(texture_size.x),int(texture_size.y)],
                "drawCalls":RenderingServer.get_rendering_info(RenderingServer.RENDERING_INFO_TOTAL_DRAW_CALLS_IN_FRAME),
                "primitives":RenderingServer.get_rendering_info(RenderingServer.RENDERING_INFO_TOTAL_PRIMITIVES_IN_FRAME)
            })
        if cfg.performance and frame==count-1:
            var pixels:=root.get_texture().get_image()
            if pixels==null or pixels.is_empty():
                return _abort("No rendered pixels after timing")
            final_pixels=[pixels.get_width(),pixels.get_height()]
        if not cfg.performance and frame in [4,16,32,count-2]:
            var img:=root.get_texture().get_image()
            if img==null or img.is_empty():
                return _abort("No active rendered pixels")
            var filename := "frame-%03d.png" % frame
            if img.save_png(cfg.out+"/"+filename)!=OK:
                return _abort("Capture write failed")
            frames.append({"file":filename,"frame":frame,"width":img.get_width(),"height":img.get_height(),"draw":Engine.get_frames_drawn(),"usec":stamp-beginning})
        await process_frame
    var data:={"finalPixels":final_pixels,"renderSamples":render_samples,"driver":DisplayServer.get_name(),"renderer":RenderingServer.get_current_rendering_method(),"gpu":RenderingServer.get_video_adapter_name(),"usec":steps,"input":input_events,"samples":samples,"screens":frames,"seat":cfg.seat,"packets":received,"peerAction":delivered_action,"peerAcknowledged":peer_acknowledged,"peer":other_seat,"process":OS.get_process_id(),"scene":scene,"engine":Engine.get_version_info().string,"user":OS.get_user_data_dir(),"drawn":Engine.get_frames_drawn(),"physics":Engine.get_physics_frames()}
    var file:=FileAccess.open(cfg.out+"/report.json",FileAccess.WRITE)
    file.store_string(JSON.stringify(data))
    file.close()
    if peer and peer.get_connection_status() != MultiplayerPeer.CONNECTION_DISCONNECTED:
        peer.close()
    quit(0)
