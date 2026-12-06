"""Strip only additive API1.15 syntax for immutable earlier source snapshots."""
import ast
import copy
from sign_out_frozen import method_defs as sign_defs, class_node as sign_class, rust_view as sign_rust

NEW_CLASSES = {"FolderRulesReview", "FolderRulesAck", "FolderRulesReadParams", "ReferenceCounts", "EditableRules", "EditableFolder", "RuleChanges", "FolderRulesProfileParams", "FolderRulesPreviewResult", "FolderRulesCapabilityParams", "FolderRulesProfileResult", "FoldersSetRulesResult"}


def method_defs(defs):
    defs = sign_defs(defs)
    for key in list(defs):
        if key.startswith("folders.preview_rules."): del defs[key]
    if "folders.set_rules.params" in defs:
        defs["folders.set_rules.params"]["properties"].pop("review", None)
        defs["folders.set_rules.result"] = {"$ref":"../common.json#/$defs/Empty"}
    return defs


def class_node(node):
    node = sign_class(node)
    if node is None: return None
    if node.name in NEW_CLASSES: return None
    node = copy.deepcopy(node)
    if node.name == "FoldersSetRulesParams":
        node.body = [n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id == "review")]
    return node


def rust_view(text, name):
    text = sign_rust(text, name)
    if name == "methods":
        text = text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::folder_rules::FolderRulesReview>,\n','')
        text = text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct FoldersSetRulesResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub folder_rules: Option<crate::folder_rules::FolderRulesAck>,\n}', 'pub type FoldersSetRulesResult = Empty;')
        text = text.split('\n// API1.15 additive closed preview;')[0]
    if name == "capabilities_gen":
        text = text.replace('        FoldersRulesPreview = "folders.rules.preview",\n','')
        text = text.replace('    ("folders.rules", "FolderRulesCapabilityParams"),\n','')
    return text.replace("API v1.15.0","API v1.14.0")
