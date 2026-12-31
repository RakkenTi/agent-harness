extends Node2D

var fired:=false
var frame:=0
var impact:=-1
var hit:=false
var partner:=""
var audio: AudioStreamPlayer
var x:=110.0

func _ready() -> void:
    # An original 80 ms decaying noise click. No melody or musical sample.
    var rng:=RandomNumberGenerator.new()
    rng.seed=86445
    var samples:=PackedByteArray()
    samples.resize(3528*2)
    for i in 3528:
        samples.encode_s16(i*2,int(rng.randf_range(-11000,11000)*pow(1.0-i/3528.0,3.0)))
    var sound:=AudioStreamWAV.new()
    sound.mix_rate=44100
    sound.format=AudioStreamWAV.FORMAT_16_BITS
    sound.data=samples
    audio=AudioStreamPlayer.new()
    audio.stream=sound
    add_child(audio)

func _input(event: InputEvent) -> void:
    if event.is_action_pressed("ui_accept") and not fired:
        fired=true
        impact=frame+1
        audio.play()

func agent_peer_input(seat: String) -> void:
    partner=seat

func agent_probe(tick:int) -> Dictionary:
    frame=tick
    # The guest outlives the host. Extra polling after a successful exchange
    # must not call an already disconnected transport during capture.
    if tick==48 and partner=="host":
        OS.delay_msec(2600)
    if fired:
        x=110.0+minf(1.0,float(frame-10)/27.0)*390.0
    hit=absf(x-370.0)<30.0
    queue_redraw()
    return {"fired":fired,"x":x,"impact":impact,"hit":hit,"partner":partner,"in_bounds":x>=100 and x<=535,"assertions":{"bounds":x>=100 and x<=535,"input":frame<12 or fired,"hitbox":hit==(frame>=26 and frame<=30)}}

func _draw()->void:
    draw_rect(Rect2(0,0,640,360),Color("#102036"))
    for i in range(1,16):
        draw_line(Vector2(i*40,64),Vector2(i*40,302),Color("#1e354b"))
    draw_line(Vector2(58,190),Vector2(570,190),Color("#527191"),2)
    draw_rect(Rect2(340,118,60,142),Color("#f89d62") if hit else Color("#324e6b"))
    draw_circle(Vector2(x,190),34,Color("#70f3db"))
    draw_circle(Vector2(x,190),20,Color("#102036"))
    draw_circle(Vector2(x,190),10,Color("#fff4c9"))
    if not partner.is_empty():
        draw_circle(Vector2(561,46),12,Color("#ffb98a") if partner=="host" else Color("#caacff"))
    draw_string(ThemeDB.fallback_font,Vector2(52,55),"LUMEN  /  01",HORIZONTAL_ALIGNMENT_LEFT,-1,22,Color("#e7f2ff"))
    draw_string(ThemeDB.fallback_font,Vector2(52,326),"PULSE IN FLIGHT" if fired else "PRESS TO SEND",HORIZONTAL_ALIGNMENT_LEFT,-1,18,Color("#91b4d4"))
