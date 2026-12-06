"""Remove only explicitly additive API1.11/1.12/1.13 shapes for older frozen snapshots."""
import ast
import copy
from pinned_order_frozen import method_defs as pinned_defs, class_node as pinned_class, rust_view as pinned_rust


def method_defs(defs):
    defs = pinned_defs(defs)
    if "chats.clear_history.params" in defs:
        defs["chats.clear_history.params"]["properties"].pop("review", None)
        defs["chats.clear_history.result"] = {"$ref": "../common.json#/$defs/Empty"}
    if "chats.leave.params" in defs:
        defs["chats.leave.params"]["properties"].pop("review", None)
        defs["chats.leave.result"] = {"$ref": "../common.json#/$defs/Empty"}
    return defs


def class_view(node):
    node = pinned_class(node)
    if node is None: return None
    if node.name in {"ProfileUpdateFields", "ProfileUpdateReview", "ProfileUpdateAck", "ProfileUpdateReadParams", "ProfileUpdateProfileParams", "ProfileUpdateMetadata", "ProfileUpdateProfileResult", "ProfileUpdateCapabilityParams", "ProfileUpdateDetail"}:
        return None
    if node.name.startswith("ChatLeave") or node.name == "ChatsLeaveResult":
        return None
    if node.name.startswith("ClearHistory") or node.name == "ChatsClearHistoryResult":
        return None
    node = copy.deepcopy(node)
    field = {"ChatsClearHistoryParams": "review", "ChatClearParams": "review_profile", "ChatsLeaveParams": "review"}.get(node.name)
    if field:
        node.body = [n for n in node.body if not (isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name) and n.target.id == field)]
    return ast.dump(node, include_attributes=False)


def rust_view(text, name):
    text = pinned_rust(text, name)
    if name == "methods":
        text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::clear_history::ClearHistoryReview>,\n', '')
        text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct ChatsClearHistoryResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub clear_history: Option<crate::clear_history::ClearHistoryAck>,\n}', 'pub type ChatsClearHistoryResult = Empty;')
        text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::chat_leave::ChatLeaveReview>,\n', '')
        text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct ChatsLeaveResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub chat_leave: Option<crate::chat_leave::ChatLeaveAck>,\n}', 'pub type ChatsLeaveResult = Empty;')
    if name == "capabilities_gen":
        text = text.replace('    /// Optional API1.11 reviewed profile. Absence preserves old advertisement.\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review_profile: Option<i64>,\n', '')
        text = text.replace('    ("chat.leave", "ChatLeaveCapabilityParams"),\n', '')
        text = text.replace('    ("profile.edit", "ProfileUpdateCapabilityParams"),\n', '')
    return text.replace("API v1.11.0", "API v1.10.0").replace("API v1.12.0", "API v1.10.0").replace("API v1.13.0", "API v1.10.0")
