"""Normalize reviewed sign-out, story selection and live-event fields for earlier snapshots."""
import ast
import copy
import comments_frozen
import max_desktop_frozen

NEW_CLASSES={"SignOutReadParams","SignOutSelf","SignOutReview","SignOutAck","SignOutProfileParams","SignOutPreviewResult","SignOutCapabilityParams","SignOutProfileResult","SignOutCleanup","SignOutSecretsDeleteParams","AccountSignOutParams","AccountSignOutResult"}

STORIES_PARAMS_SCHEMA = {
    "type": "object",
    "required": ["account_id", "user_id"],
    "properties": {
        "account_id": {"$ref": "../common.json#/$defs/AccountId"},
        "user_id": {"$ref": "../common.json#/$defs/Id"},
        "story_id": {
            "description": "Optional active story whose media the caller explicitly requests.",
            "$ref": "../common.json#/$defs/Id",
        },
    },
    "additionalProperties": True,
}
STORIES_PARAMS_CLASS = ast.dump(ast.parse('''@dataclass(kw_only=True, slots=True)
class StoriesListParams:
    """stories.list.params (methods/contacts.json)."""

    account_id: str
    user_id: str
    story_id: str | None = None
''').body[0], include_attributes=False)
STORIES_PARAMS_RUST = '''#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StoriesListParams {
    pub account_id: AccountId,
    pub user_id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<Id>,
}'''
LIVE_EVENT_CLASSES = {
    "messages.upsert": "MessagesUpsertEvent",
    "reaction.changed": "ReactionChangedEvent",
    "message.edited": "MessageEditedEvent",
    "read.outbox": "ReadOutboxEvent",
    "presence": "PresenceEvent",
}
LIVE_FIELD = ast.dump(ast.parse("live: bool = False").body[0], include_attributes=False)
MP4_FIELD = ast.dump(ast.parse("mp4_video: bool | None = None").body[0], include_attributes=False)
MAX_LEAVE_PROFILE_FIELD = ast.dump(ast.parse("review_profile: Literal[1, 2]").body[0], include_attributes=False)
MAX_JOIN_KIND_FIELD = ast.dump(ast.parse("kind: Literal['supergroup', 'basicGroup', 'broadcast'] | None = field(metadata={'wire_null': True})").body[0], include_attributes=False)


def method_defs(defs):
    defs=copy.deepcopy(defs)
    comments_frozen.strip_defs(defs)
    max_desktop_frozen.strip_defs(defs)
    join_params = defs.get("group.preview_join_by_link.params")
    join_result = defs.get("group.preview_join_by_link.result")
    if join_params and join_params["properties"]["link"]["pattern"] == r"^https://(?:t\.me/(?:\+|joinchat/)|max\.ru/join/)[A-Za-z0-9_-]+$":
        join_params["properties"]["link"]["pattern"] = r"^https://t\.me/(?:\+|joinchat/)[A-Za-z0-9_-]+$"
    if join_result and join_result["properties"]["kind"]["anyOf"][0]["enum"] == ["supergroup", "basicGroup", "broadcast"]:
        [telegram] = join_result.pop("allOf")
        join_result["properties"]["chat_id"] = telegram["then"]["properties"]["chat_id"]
        join_result["properties"]["kind"]["anyOf"][0]["enum"] = ["supergroup"]
        for branch in join_result["oneOf"][:2]:
            assert branch["properties"]["kind"] == {"enum": ["supergroup", "basicGroup", "broadcast"]}
            branch["properties"]["kind"] = {"const": "supergroup"}
    if defs.get("stories.list.params") == STORIES_PARAMS_SCHEMA:
        defs["stories.list.params"] = {"$ref": "common.json#/$defs/UserParams"}
    for key in list(defs):
        if key.startswith("account.preview_sign_out."):del defs[key]
    if "account.sign_out.params" in defs:
        defs["account.sign_out.params"]={"$ref":"common.json#/$defs/AccountParams"}
        defs["account.sign_out.result"]={"$ref":"../common.json#/$defs/Empty"}
    if "secrets.delete.params" in defs:defs["secrets.delete.params"]["properties"].pop("sign_out",None)
    return defs


def class_node(node):
    if node.name in NEW_CLASSES:return None
    if node.name == "StoriesListParams" and ast.dump(node, include_attributes=False) == STORIES_PARAMS_CLASS:
        return None  # The historical alias had no ClassDef in the snapshot.
    node=copy.deepcopy(node)
    node=comments_frozen.strip_class(node)
    if node is None:return None
    node=max_desktop_frozen.strip_class(node)
    if node is None:return None
    if node.name == "SendFileParams":
        node.body = [field for field in node.body if ast.dump(field, include_attributes=False) != MP4_FIELD]
    if node.name == "ChatLeaveCapabilityParams":
        for index, field in enumerate(node.body):
            if ast.dump(field, include_attributes=False) == MAX_LEAVE_PROFILE_FIELD:
                node.body[index] = ast.parse("review_profile: Literal[1]").body[0]
    if node.name == "GroupPreviewJoinByLinkResult":
        for index, field in enumerate(node.body):
            if ast.dump(field, include_attributes=False) == MAX_JOIN_KIND_FIELD:
                node.body[index] = ast.parse("kind: Literal['supergroup'] | None = field(metadata={'wire_null': True})").body[0]
    if node.name in LIVE_EVENT_CLASSES.values() and len(node.body) > 1:
        if ast.dump(node.body[1], include_attributes=False) == LIVE_FIELD:
            del node.body[1]
    if node.name=="SecretsDeleteParams":
        node.body=[n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id=="sign_out")]
    return node


def rust_view(text,name):
    text=comments_frozen.rust_view(text,name)
    text=max_desktop_frozen.rust_view(text,name)
    if name=="methods":
        text = text.replace(STORIES_PARAMS_RUST, "pub type StoriesListParams = UserParams;", 1)
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutParams {\n    pub account_id: AccountId,\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::sign_out::SignOutReview>,\n}', 'pub type AccountSignOutParams = AccountParams;\n')
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutAck>,\n}', 'pub type AccountSignOutResult = Empty;')
        text=text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutCleanup>,\n','')
        text=text.split('\n// API1.16 additive closed preview;')[0]
    if name=="capabilities_gen":
        text = text.replace('        SendScheduleAlbum = "send.schedule_album",\n', "", 1)
        text = text.replace('        SendScheduleFile = "send.schedule_file",\n', "", 1)
        text=text.replace('        SignOutPreview = "sign_out.preview",\n','')
        text=text.replace('    ("sign_out", "SignOutCapabilityParams"),\n','')
        text=text.replace('    /// Opt in to selecting supported MP4 attachments as videos on the desktop.\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub mp4_video: Option<bool>,\n', '', 1)
    return text.replace('API v1.16.0','API v1.15.0')
