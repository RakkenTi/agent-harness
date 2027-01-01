extends RefCounted

# Godot's lossy RGB WebP encoder emits a standalone VP8 keyframe. Wrap those
# frames in a silent WebM track without launching an external encoder.
const STRIDE := 6
const MAX_FRAMES := 100
const MAX_EDGE := 640
const MAX_BYTES := 16777216
const MAX_MS := 30000

var frames := []
var error := ""
var source_size := Vector2i.ZERO
var size := Vector2i.ZERO
var _blocks := PackedByteArray()
var _drawn := -1


static func _be(value: int, length: int) -> PackedByteArray:
	var data := PackedByteArray()
	for i in range(length - 1, -1, -1):
		data.append((value >> (8 * i)) & 255)
	return data


static func _element(id: String, payload: PackedByteArray) -> PackedByteArray:
	# Four-byte EBML size with the marker bit set. All elements fit in 28 bits.
	return id.hex_decode() + _be(0x10000000 | payload.size(), 4) + payload


func capture(image: Image, frame: int, drawn: int, elapsed_ms: int) -> void:
	if not error.is_empty():
		return
	if not image or image.is_empty() or image.get_width() > 4096 or image.get_height() > 4096 \
			or image.get_width() * image.get_height() > 4194304 or drawn <= _drawn:
		error = "No new bounded viewport frame."
		return
	if frames.size() >= MAX_FRAMES or elapsed_ms < 0 or elapsed_ms >= MAX_MS \
			or (frames.is_empty() and elapsed_ms != 0) \
			or (not frames.is_empty() and (elapsed_ms <= frames.back().elapsedMs or frame <= frames.back().frame)):
		error = "Video frame or time limit reached."
		return
	if frames.is_empty():
		source_size = image.get_size()
		var scale := minf(1.0, float(MAX_EDGE) / maxi(source_size.x, source_size.y))
		size = Vector2i((Vector2(source_size) * scale).round()).max(Vector2i.ONE)
	if source_size != image.get_size():
		error = "Viewport size changed during recording."
		return
	if size != source_size:
		image.resize(size.x, size.y, Image.INTERPOLATE_BILINEAR)
	image.convert(Image.FORMAT_RGB8)
	var webp := image.save_webp_to_buffer(true, 0.78)
	if webp.size() < 30 or webp.slice(0, 4) != "RIFF".to_ascii_buffer() \
			or webp.slice(8, 16) != "WEBPVP8 ".to_ascii_buffer() \
			or webp.decode_u32(4) != webp.size() - 8 or webp.decode_u32(16) < 10 \
			or webp.decode_u32(16) > webp.size() - 20 or webp[20] & 1 \
			or webp.slice(23, 26) != "9d012a".hex_decode() \
			or webp.decode_u16(26) != size.x or webp.decode_u16(28) != size.y:
		error = "Godot could not encode a VP8 frame."
		return
	var keyframe := webp.slice(20, 20 + webp.decode_u32(16))
	# Track 1, signed millisecond offset from cluster zero, keyframe flag.
	var block := _element("a3", PackedByteArray([0x81]) + _be(elapsed_ms, 2) + PackedByteArray([0x80]) + keyframe)
	if _blocks.size() + block.size() > MAX_BYTES - 1024:
		error = "Video reached the 16 MiB limit."
		return
	_blocks.append_array(block)
	_drawn = drawn
	frames.append({"frame":frame, "elapsedMs":elapsed_ms})


func encode(duration_ms: int) -> PackedByteArray:
	if frames.size() < 2 or duration_ms <= frames.back().elapsedMs or duration_ms > MAX_MS:
		return []
	var header := _element("1a45dfa3", _element("4282", "webm".to_ascii_buffer())
		+ _element("4287", _be(2, 1)) + _element("4285", _be(2, 1)))
	var duration := PackedByteArray()
	duration.resize(8)
	duration.encode_double(0, duration_ms)
	duration.reverse()
	var app := "Agent Scene".to_ascii_buffer()
	var info := _element("1549a966", _element("2ad7b1", _be(1000000, 3))
		+ _element("4489", duration) + _element("4d80", app) + _element("5741", app))
	var dimensions := _element("e0", _element("b0", _be(size.x, 2)) + _element("ba", _be(size.y, 2)))
	var track := _element("ae", _element("d7", _be(1, 1)) + _element("73c5", _be(1, 1))
		+ _element("83", _be(1, 1)) + _element("86", "V_VP8".to_ascii_buffer()) + dimensions)
	var cluster := _element("1f43b675", _element("e7", _be(0, 1)) + _blocks)
	return header + _element("18538067", info + _element("1654ae6b", track) + cluster)
