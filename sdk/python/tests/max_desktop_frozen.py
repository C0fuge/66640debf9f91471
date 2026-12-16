"""Project reviewed desktop media and bounded-download additions onto earlier snapshots."""
import ast
import re


_SELECTOR_SCHEMA = {"$ref": "../common.json#/$defs/Id"}
_ALBUM_FILENAME_SCHEMA = {"type": ["string", "null"]}
_MAX_BYTES_SCHEMA = {"type": ["integer", "null"], "minimum": 1, "maximum": 2_147_483_648}
_SELECTOR_GATE = [{"param": "attachment_id", "capability": "media.attachments"}]
_BOUNDED_GATE = {"param": "max_bytes", "capability": "media.download_bounded"}
_SCHEDULE_ALBUM_GATE = {"param": "schedule_at", "capability": "send.schedule_album"}
_OPTIONAL_FIELD = '    #[serde(default, skip_serializing_if = "Option::is_none")]\n'
_HISTORY = {
    "HistorySampleBeforeParams": (
        "",
        "    pub account_id: AccountId,\n    pub chat_id: Id,\n"
        "    pub before_at: Timestamp,\n    pub limit: Limit,\n",
    ),
    "HistorySampleBeforeResult": (", Default", "    pub messages: Vec<Message>,\n"),
}


def registry_view(methods):
    for method in methods:
        if method["name"] == "history.sample_before":
            continue
        if method["name"] == "media.download" and method.get("gated_params") in (
            _SELECTOR_GATE,
            [*_SELECTOR_GATE, _BOUNDED_GATE],
        ):
            method = {key: value for key, value in method.items() if key != "gated_params"}
        if method["name"] == "messages.send_album" and method["gated_params"][-1:] == [_SCHEDULE_ALBUM_GATE]:
            method = {**method, "gated_params": method["gated_params"][:-1]}
        yield method


def strip_defs(defs):
    for name in ("history.sample_before.params", "history.sample_before.result"):
        defs.pop(name, None)
    for name in ("media.download.params", "media.download.result"):
        properties = defs.get(name, {}).get("properties", {})
        if properties.get("attachment_id") == _SELECTOR_SCHEMA:
            del properties["attachment_id"]
    download_properties = defs.get("media.download.params", {}).get("properties", {})
    if download_properties.get("max_bytes") == _MAX_BYTES_SCHEMA:
        del download_properties["max_bytes"]
    album_properties = defs.get("AlbumItem", {}).get("properties", {})
    if album_properties.get("filename") == _ALBUM_FILENAME_SCHEMA:
        del album_properties["filename"]


def strip_class(node):
    if node.name in _HISTORY:
        return None
    fields = {
        "MediaDownloadParams": ("attachment_id: str | None = None", "max_bytes: int | None = None"),
        "MediaDownloadResult": ("attachment_id: str | None = None",),
        "SendAlbumParams": ("layout: str | None = None",),
        "AlbumItem": ("filename: str | None = None",),
    }
    for source in fields.get(node.name, ()):
        field = ast.dump(ast.parse(source).body[0])
        for index, statement in enumerate(node.body):
            if ast.dump(statement) == field:
                del node.body[index]
                break
    return node


def rust_view(text, name):
    if name == "methods":
        for struct, (derive, body) in _HISTORY.items():
            definition = (
                f"#[derive(Debug, Clone, PartialEq, Serialize, Deserialize{derive})]\n"
                f'#[serde(deny_unknown_fields)]\npub struct {struct} {{\n{body}}}\n\n'
            )
            text = text.replace(definition, "")
        fields = (
            ("MediaDownloadParams", "attachment_id: Option<Id>"),
            ("MediaDownloadParams", "max_bytes: Option<u64>"),
            ("MediaDownloadResult", "attachment_id: Option<Id>"),
            ("AlbumItem", "filename: Option<String>"),
        )
        for struct, field in fields:
            text = re.sub(
                rf"pub struct {struct} \{{\n[^}}]*\}}",
                lambda match: match[0].replace(_OPTIONAL_FIELD + f"    pub {field},\n", "", 1),
                text, count=1,
            )
    if name == "capabilities_gen":
        text = text.replace('        HistorySampleBefore = "history.sample_before",\n', "")
        text = text.replace('        MediaAttachments = "media.attachments",\n', "")
        text = text.replace('        MediaDownloadBounded = "media.download_bounded",\n', "", 1)
        text = text.replace('        MediaDownloadBoundedHttp = "media.download_bounded_http",\n', "", 1)
        text = text.replace(
            "    /// `single_message` sends all attachments in one native message.\n"
            + _OPTIONAL_FIELD + "    pub layout: Option<String>,\n",
            "",
        )
    return text
