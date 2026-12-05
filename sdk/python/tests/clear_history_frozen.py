"""Remove only explicitly additive API1.11/1.12 shapes for older frozen snapshots."""
import ast
import copy


def method_defs(defs):
    defs = copy.deepcopy(defs)
    if "chats.clear_history.params" in defs:
        defs["chats.clear_history.params"]["properties"].pop("review", None)
        defs["chats.clear_history.result"] = {"$ref": "../common.json#/$defs/Empty"}
    return defs


def class_view(node):
    if node.name in {"ProfileUpdateFields", "ProfileUpdateReview", "ProfileUpdateAck", "ProfileUpdateReadParams", "ProfileUpdateProfileParams", "ProfileUpdateMetadata", "ProfileUpdateProfileResult", "ProfileUpdateCapabilityParams", "ProfileUpdateDetail"}:
        return None
    if node.name.startswith("ClearHistory") or node.name == "ChatsClearHistoryResult":
        return None
    node = copy.deepcopy(node)
    field = {"ChatsClearHistoryParams": "review", "ChatClearParams": "review_profile"}.get(node.name)
    if field:
        node.body = [n for n in node.body if not (isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name) and n.target.id == field)]
    return ast.dump(node, include_attributes=False)


def rust_view(text, name):
    if name == "methods":
        text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::clear_history::ClearHistoryReview>,\n', '')
        text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct ChatsClearHistoryResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub clear_history: Option<crate::clear_history::ClearHistoryAck>,\n}', 'pub type ChatsClearHistoryResult = Empty;')
    if name == "capabilities_gen":
        text = text.replace('    /// Optional API1.11 reviewed profile. Absence preserves old advertisement.\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review_profile: Option<i64>,\n', '')
        text = text.replace('    ("profile.edit", "ProfileUpdateCapabilityParams"),\n', '')
    return text.replace("API v1.11.0", "API v1.10.0").replace("API v1.12.0", "API v1.10.0")
