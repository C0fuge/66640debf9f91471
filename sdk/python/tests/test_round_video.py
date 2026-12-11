"""A real WebKitGTK mock camera/microphone capture and hostile metadata changes."""
import io
from pathlib import Path
import shutil
import subprocess

import pytest

from contact_hub_sdk.round_video import (
    MAX_ROUND_VIDEO_BYTES, RoundVideoError, RoundVideoMetadata, _sps_shape, round_video_metadata,
)

# WebKitGTK 2.54.4 MediaRecorder, 250 ms timeslice, a 360 square canvas
# drawn from the GTK mock capture device and its mock microphone.
FIXTURE = Path(__file__).parent / "fixtures" / "webkitgtk-round-video.mp4"


def test_original_fragment_and_codec_headers_prove_square_round_video():
    with FIXTURE.open("rb") as held:
        metadata = round_video_metadata(held, FIXTURE.stat().st_size)
        assert metadata == RoundVideoMetadata(709, 1, 360, 360)
        assert held.tell() == 0


@pytest.mark.skipif(shutil.which("ffmpeg") is None, reason="external decoder unavailable")
def test_real_synthetic_recording_decodes_both_tracks():
    subprocess.run(
        ["ffmpeg", "-v", "error", "-err_detect", "explode", "-i", str(FIXTURE),
         "-map", "0:v:0", "-map", "0:a:0", "-f", "null", "-"],
        check=True, stdout=subprocess.DEVNULL, capture_output=False,
    )


def mutate(original, marker, offset, replacement):
    position = original.index(marker) + offset
    return original[:position] + replacement + original[position + len(replacement):]


def test_wrong_codecs_shapes_durations_and_payload_boundaries_fail_closed():
    original = FIXTURE.read_bytes()
    broken = [
        original[:-1], original + original,
        mutate(original, b"avc1", 0, b"vp09"),
        mutate(original, b"mp4a", 0, b"Opus"),
        mutate(original, b"tkhd", 4 + 76, bytes.fromhex("01690000")),
        mutate(original, bytes.fromhex("05021208"), 2, bytes.fromhex("2a08")),
        mutate(original, b"tfdt", 8, bytes.fromhex("ffffffff")),
        mutate(original, b"trun", 12, bytes.fromhex("00000000")),
        mutate(original, b"trun", 20, bytes.fromhex("ffffffff")),
    ]
    for source in broken:
        with io.BytesIO(source) as stream:
            with pytest.raises(RoundVideoError):
                round_video_metadata(stream, len(source))
            assert stream.tell() == 0
    with pytest.raises(RoundVideoError):
        round_video_metadata(io.BytesIO(original), MAX_ROUND_VIDEO_BYTES + 1)


def test_smaller_display_crop_cannot_hide_oversized_coded_raster():
    def ue(number):
        value = format(number + 1, "b")
        return "0" * (len(value) - 1) + value

    def baseline_sps(coded_width):
        # A 368-high progressive 4:2:0 raster displayed as 360 square.
        bits = ("".join(ue(value) for value in (0, 0, 0, 0, 1)) + "0"
                + ue(coded_width // 16 - 1) + ue(22) + "111"
                + ue(0) + ue((coded_width - 360) // 2) + ue(0) + ue(4) + "1")
        bits += "0" * (-len(bits) % 8)
        return b"\x67\x42\xc0\x1f" + int(bits, 2).to_bytes(len(bits) // 8, "big")

    assert _sps_shape(baseline_sps(368)) == (360, 360)
    with pytest.raises(RoundVideoError):
        _sps_shape(baseline_sps(656))
