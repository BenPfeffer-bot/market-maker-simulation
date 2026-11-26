# Keeps one Piper voice loaded: a text per line in, its audio out, so that a call does not pay
# for loading the model. Run by `piper.rs` with the interpreter of the voices folder.
#
# Out: frames of a little-endian u32 length and that many bytes of 16-bit mono PCM; a length of
# 0 ends a text, 0xFFFFFFFF means it failed. The first frame, once the voice is loaded and has
# spoken once, is the sample rate (a length of 4).
import struct
import sys

from piper import PiperVoice


def frame(data):
    out.write(struct.pack("<I", len(data)))
    out.write(data)


def end(code=0):
    out.write(struct.pack("<I", code))
    out.flush()


out = sys.stdout.buffer
voice = PiperVoice.load(sys.argv[1])
for _ in voice.synthesize(sys.argv[2]):
    pass
frame(struct.pack("<I", voice.config.sample_rate))
out.flush()
for line in sys.stdin.buffer:
    text = line.decode("utf-8", "replace").strip()
    if not text:
        end()
        continue
    try:
        for chunk in voice.synthesize(text):
            frame(chunk.audio_int16_bytes)
            out.flush()
        end()
    except Exception as e:
        print(e, file=sys.stderr)
        end(0xFFFFFFFF)
