"""Strip only the API1.14 pinned-order additions for frozen earlier snapshots."""
import ast
import copy
from folder_rules_frozen import method_defs as folder_defs, class_node as folder_class, rust_view as folder_rust


def method_defs(defs):
    defs = folder_defs(defs)
    for key in list(defs):
        if key.startswith("chats.preview_pinned_order."): del defs[key]
    if "chats.reorder_pinned.params" in defs:
        defs["chats.reorder_pinned.params"]["properties"].pop("review", None)
        defs["chats.reorder_pinned.result"] = {"$ref":"../common.json#/$defs/Empty"}
    return defs


def class_node(node):
    node = folder_class(node)
    if node is None: return None
    if node.name.startswith("Pinned") or node.name == "ChatsReorderPinnedResult": return None
    node = copy.deepcopy(node)
    if node.name == "ChatsReorderPinnedParams":
        node.body = [n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id == "review")]
    return node


def rust_view(text, name):
    text = folder_rust(text, name)
    if name == "methods":
        text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::pinned_order::PinnedOrderReview>,\n','')
        text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct ChatsReorderPinnedResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub pinned_order: Option<crate::pinned_order::PinnedOrderAck>,\n}', 'pub type ChatsReorderPinnedResult = Empty;')
        text = text.split('\n// API1.14 additive closed preview;')[0]
    if name == "capabilities_gen":
        text = text.replace('        ChatReorderPinnedPreview = "chat.reorder_pinned.preview",\n','')
        text = text.replace('    ("chat.reorder_pinned", "PinnedOrderCapabilityParams"),\n','')
    return text.replace("API v1.14.0","API v1.13.0")
