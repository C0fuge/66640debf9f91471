"""Fail-closed interpretation of optional capability promises, not cleanup authority."""
from collections.abc import Mapping
from typing import Any


def file_source_released_on_success(capabilities: Mapping[str, Any]) -> bool:
    """Recognize only API 1.2's exact send.file source-lifetime promise.

    Upload support remains independent. A successful attempt, source identity,
    reference ownership and live-reader exclusion still have to be established.
    """
    flag = capabilities.get("send.file")
    return isinstance(flag, dict) and type(flag.get("source_release")) is str and flag["source_release"] == "on_success"


def group_photo_upload_supported(capabilities: Mapping[str, Any]) -> bool:
    """Only the exact API1.8 declaration grants support; it grants no source permit."""
    flag = capabilities.get("group.photo.upload")
    return (isinstance(flag, dict) and set(flag) == {"source", "image", "max_bytes"}
            and type(flag["source"]) is str and flag["source"] == "host_bytes_v1"
            and type(flag["image"]) is str and flag["image"] == "png_rgb8_square_v1"
            and type(flag["max_bytes"]) is int and flag["max_bytes"] == 1048576)
