"""Normalize reviewed sign-out, story selection and live-event fields for earlier snapshots."""
import ast
import copy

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
LIVE_EVENT_CLASSES = {"messages.upsert": "MessagesUpsertEvent", "reaction.changed": "ReactionChangedEvent"}
LIVE_FIELD = ast.dump(ast.parse("live: bool = False").body[0], include_attributes=False)


def method_defs(defs):
    defs=copy.deepcopy(defs)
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
    if node.name in LIVE_EVENT_CLASSES.values() and len(node.body) > 1:
        if ast.dump(node.body[1], include_attributes=False) == LIVE_FIELD:
            del node.body[1]
    if node.name=="SecretsDeleteParams":
        node.body=[n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id=="sign_out")]
    return node


def rust_view(text,name):
    if name=="methods":
        text = text.replace(STORIES_PARAMS_RUST, "pub type StoriesListParams = UserParams;", 1)
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutParams {\n    pub account_id: AccountId,\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::sign_out::SignOutReview>,\n}', 'pub type AccountSignOutParams = AccountParams;\n')
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutAck>,\n}', 'pub type AccountSignOutResult = Empty;')
        text=text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutCleanup>,\n','')
        text=text.split('\n// API1.16 additive closed preview;')[0]
    if name=="capabilities_gen":
        text=text.replace('        SignOutPreview = "sign_out.preview",\n','')
        text=text.replace('    ("sign_out", "SignOutCapabilityParams"),\n','')
    return text.replace('API v1.16.0','API v1.15.0')
