"""Project reviewed desktop media additions onto earlier wire snapshots."""
import ast
import re


_SELECTOR_SCHEMA = {"$ref": "../common.json#/$defs/Id"}
_ALBUM_FILENAME_SCHEMA = {"type": ["string", "null"]}
_SELECTOR_GATE = [{"param": "attachment_id", "capability": "media.attachments"}]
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
        if method["name"] == "media.download" and method.get("gated_params") == _SELECTOR_GATE:
            method = {key: value for key, value in method.items() if key != "gated_params"}
        yield method


def strip_defs(defs):
    for name in ("history.sample_before.params", "history.sample_before.result"):
        defs.pop(name, None)
    for name in ("media.download.params", "media.download.result"):
        properties = defs.get(name, {}).get("properties", {})
        if properties.get("attachment_id") == _SELECTOR_SCHEMA:
            del properties["attachment_id"]
    album_properties = defs.get("AlbumItem", {}).get("properties", {})
    if album_properties.get("filename") == _ALBUM_FILENAME_SCHEMA:
        del album_properties["filename"]


def strip_class(node):
    if node.name in _HISTORY:
        return None
    fields = {
        "MediaDownloadParams": "attachment_id: str | None = None",
        "MediaDownloadResult": "attachment_id: str | None = None",
        "SendAlbumParams": "layout: str | None = None",
        "AlbumItem": "filename: str | None = None",
    }
    if source := fields.get(node.name):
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
        fields = {
            "MediaDownloadParams": "attachment_id: Option<Id>",
            "MediaDownloadResult": "attachment_id: Option<Id>",
            "AlbumItem": "filename: Option<String>",
        }
        for struct, field in fields.items():
            text = re.sub(
                rf"pub struct {struct} \{{\n[^}}]*\}}",
                lambda match: match[0].replace(_OPTIONAL_FIELD + f"    pub {field},\n", "", 1),
                text, count=1,
            )
    if name == "capabilities_gen":
        text = text.replace('        HistorySampleBefore = "history.sample_before",\n', "")
        text = text.replace('        MediaAttachments = "media.attachments",\n', "")
        text = text.replace(
            "    /// `single_message` sends all attachments in one native message.\n"
            + _OPTIONAL_FIELD + "    pub layout: Option<String>,\n",
            "",
        )
    return text
