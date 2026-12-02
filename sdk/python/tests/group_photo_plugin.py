"""Synthetic protocol fixture; no stage, source service, file IO or remote upload."""
from contact_hub_sdk import method
from echo_plugin import Echo

CAP = {"source": "host_bytes_v1", "image": "png_rgb8_square_v1", "max_bytes": 1048576}


class PhotoEcho(Echo):
    preview_calls = 0
    edit_calls = 0

    def get_capabilities(self):
        caps = {**super().get_capabilities(), "group.photo": True}
        version = self.core_api_version
        if version is not None and version[0] == 1 and version[1] >= 8:
            caps["group.photo.upload"] = CAP
        return caps

    @method("group.preview_photo")
    async def preview(self, account, params):
        self.preview_calls += 1
        return {"context": "b" * 32, "title": "Synthetic group", "kind": "supergroup", "current": "absent",
                "operation": "set", "source": {"size": 1, "sha256": "a" * 64,
                "format": "png_rgb8_square_v1", "width": 160, "height": 160}}

    @method("group.edit_photo")
    async def frozen_removal(self, account, params):
        self.edit_calls += 1
        return {}

    @method("x-echo.photo_counts")
    async def counts(self, account, params):
        return {"preview": self.preview_calls, "edit": self.edit_calls}


if __name__ == "__main__":
    PhotoEcho().run()
