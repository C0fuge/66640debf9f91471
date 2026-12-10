"""Read the upload metadata from a held file.

Keep the metadata acceptance rules aligned with Core's managed-stage preflight.
"""
from itertools import count
from struct import unpack


class InvalidVideo(ValueError):
    pass


def video_track(stream, size):
    budget = count()

    def read(offset, length, end):
        if offset + length > end:
            raise InvalidVideo()
        stream.seek(offset)
        data = stream.read(length)
        if len(data) != length:
            raise InvalidVideo()
        return data

    def boxes(start, end):
        while start < end:
            if next(budget) >= 4096:
                raise InvalidVideo()
            length, kind = unpack(">I4s", read(start, 8, end))
            header = 8
            if length == 1:
                length, = unpack(">Q", read(start + header, 8, end))
                header = 16
            elif length == 0:
                length = end - start
            if not header <= length <= end - start:
                raise InvalidVideo()
            yield kind, start + header, start + length
            start += length

    def duration(start, end):
        version = read(start, 1, end)[0]
        if version == 0:
            scale, ticks = unpack(">II", read(start + 12, 8, end))
            if ticks == 0xFFFFFFFF:
                return None
        elif version == 1:
            scale, ticks = unpack(">IQ", read(start + 20, 12, end))
            if ticks == 0xFFFFFFFFFFFFFFFF:
                return None
        else:
            raise InvalidVideo()
        return ticks / scale if scale and ticks else None

    try:
        root = boxes(0, size)
        first = next(root, None)
        if first is None or first[0] != b"ftyp":
            raise InvalidVideo()
        for kind, start, end in root:
            if kind != b"moov":
                continue
            movie = list(boxes(start, end))
            for track_kind, track_start, track_end in movie:
                if track_kind != b"trak":
                    continue
                track = {kind: (start, end) for kind, start, end in boxes(track_start, track_end)}
                if b"tkhd" not in track or b"mdia" not in track:
                    continue
                media = {kind: (start, end) for kind, start, end in boxes(*track[b"mdia"])}
                if b"hdlr" not in media or b"mdhd" not in media:
                    continue
                handler_start, handler_end = media[b"hdlr"]
                if read(handler_start + 8, 4, handler_end) != b"vide":
                    continue
                header_start, header_end = track[b"tkhd"]
                version = read(header_start, 1, header_end)[0]
                offset = {0: 76, 1: 88}.get(version)
                if offset is None:
                    raise InvalidVideo()
                width, height = (value >> 16 for value in unpack(">II", read(header_start + offset, 8, header_end)))
                seconds = duration(*media[b"mdhd"])
                if seconds is None:
                    seconds = next((duration(start, end) for name, start, end in movie if name == b"mvhd"), None)
                if width and height and seconds is not None and 0 < seconds < 2**31:
                    return seconds, width, height
        raise InvalidVideo()
    finally:
        stream.seek(0)
