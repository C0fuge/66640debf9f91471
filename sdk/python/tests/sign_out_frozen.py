"""Strip only additive API1.16 sign-out syntax from immutable earlier snapshots."""
import ast
import copy

NEW_CLASSES={"SignOutReadParams","SignOutSelf","SignOutReview","SignOutAck","SignOutProfileParams","SignOutPreviewResult","SignOutCapabilityParams","SignOutProfileResult","SignOutCleanup","SignOutSecretsDeleteParams","AccountSignOutParams","AccountSignOutResult"}


def method_defs(defs):
    defs=copy.deepcopy(defs)
    for key in list(defs):
        if key.startswith("account.preview_sign_out."):del defs[key]
    if "account.sign_out.params" in defs:
        defs["account.sign_out.params"]={"$ref":"common.json#/$defs/AccountParams"}
        defs["account.sign_out.result"]={"$ref":"../common.json#/$defs/Empty"}
    if "secrets.delete.params" in defs:defs["secrets.delete.params"]["properties"].pop("sign_out",None)
    return defs


def class_node(node):
    if node.name in NEW_CLASSES:return None
    node=copy.deepcopy(node)
    if node.name=="SecretsDeleteParams":
        node.body=[n for n in node.body if not (isinstance(n,ast.AnnAssign) and isinstance(n.target,ast.Name) and n.target.id=="sign_out")]
    return node


def rust_view(text,name):
    if name=="methods":
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutParams {\n    pub account_id: AccountId,\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub review: Option<crate::sign_out::SignOutReview>,\n}', 'pub type AccountSignOutParams = AccountParams;\n')
        text=text.replace('#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\npub struct AccountSignOutResult {\n    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutAck>,\n}', 'pub type AccountSignOutResult = Empty;')
        text=text.replace('    #[serde(default, skip_serializing_if = "Option::is_none")]\n    pub sign_out: Option<crate::sign_out::SignOutCleanup>,\n','')
        text=text.split('\n// API1.16 additive closed preview;')[0]
    if name=="capabilities_gen":
        text=text.replace('        SignOutPreview = "sign_out.preview",\n','')
        text=text.replace('    ("sign_out", "SignOutCapabilityParams"),\n','')
    return text.replace('API v1.16.0','API v1.15.0')
