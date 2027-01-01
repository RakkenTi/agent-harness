@tool
extends RefCounted

const SIZES := ["640x360", "1280x720", "360x640", "1920x1080"]
const LENGTHS := [120, 600]
const RUNNER := "res://addons/agent_scene/playtest.gd"


static func valid_name(value: String) -> bool:
	if value.is_empty() or value.length() > 128 or value.begins_with("-"):
		return false
	for ch in value:
		if not ch.is_valid_ascii_identifier() and not ch.is_valid_int() and ch not in ["-", " "]:
			return false
	return value == value.strip_edges()


static func valid_path(path: String) -> bool:
	if path.length() > 512:
		return false
	for part in path.split("/"):
		if not valid_name(part):
			return false
	return true


static func valid_scene(scene: String) -> bool:
	return scene.begins_with("res://") and scene.ends_with(".tscn") \
		and valid_path(scene.trim_prefix("res://").trim_suffix(".tscn"))


static func parse(args: PackedStringArray) -> Dictionary:
	if args.size() < 7 or args.size() > 13 or not valid_scene(args[0]) \
			or args[1].length() != 64 or not args[1].is_valid_hex_number(false) or args[2] not in SIZES \
			or (args[3] != "-" and not valid_name(args[3])) \
			or (args[4] not in ["-", "."] and not valid_path(args[4])) \
			or args[5].length() != 24 or not args[5].is_valid_hex_number(false) or args[6] not in ["120", "600"]:
		return {}
	var request := {"inputs":[], "resize":false, "video":false}
	if args[3] != "-":
		request.inputs.append(args[3])
	var index := 7
	if index < args.size() and args[index] == "compare":
		if args.size() < 10 or args[8] not in SIZES or args[8] == args[2] \
				or (args[9] not in ["-", "."] and not valid_path(args[9])):
			return {}
		request.resize = true
		index += 3
	if index < args.size() and args[index] == "then":
		if request.inputs.is_empty() or index + 1 >= args.size() or not valid_name(args[index + 1]):
			return {}
		request.inputs.append(args[index + 1])
		index += 2
	if index < args.size() and args[index] == "webm":
		request.video = true
		index += 1
	return request if index == args.size() else {}


static func valid(args: PackedStringArray) -> bool:
	return not parse(args).is_empty()


static func directory(token: String) -> String:
	return "user://agent-playtest-" + token


static func command(args: PackedStringArray) -> PackedStringArray:
	if not valid(args):
		return []
	var flags := PackedStringArray(["--path", ProjectSettings.globalize_path("res://").trim_suffix("/"),
		"--windowed", "--resolution", args[2], "--max-fps", "60", "--quit-after", "1200",
		"--script", RUNNER, "--"])
	flags.append_array(args)
	return flags
