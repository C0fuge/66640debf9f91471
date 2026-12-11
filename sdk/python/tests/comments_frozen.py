"""Project only the reviewed comment additions out of older frozen snapshots."""
import ast
import re
from textwrap import dedent


_ID = {"$ref": "../common.json#/$defs/Id"}
_METHOD_FIELDS = {
    "messages.send.params": ("comment_review", {"$ref": "#/$defs/CommentReview"}, "comment_to"),
    "replies.list.result": ("thread_root_message_id", _ID, "thread_chat_id"),
}
_REVIEW_SCHEMA = {
    "description": "Exact discussion target observed for an original channel post.",
    "type": "object",
    "required": ["thread_chat_id", "root_message_id"],
    "properties": {"thread_chat_id": _ID, "root_message_id": _ID},
    "x-comments-validation": True,
    "additionalProperties": False,
}
_PY_FIELDS = {
    "MessagesSendParams": "comment_review: CommentReview | None = None",
    "RepliesListResult": "thread_root_message_id: str | None = None",
}
_PY_REVIEW = ast.dump(ast.parse('''@dataclass(kw_only=True, slots=True)
class CommentReview:
    """Exact discussion target observed for an original channel post."""

    __wire_strict__ = True

    __wire_comments__ = True

    thread_chat_id: str
    root_message_id: str
''').body[0])
_PY_MARKER = ast.dump(ast.parse("__wire_comments__ = True").body[0])

_RUST_MACRO = '''// Let Serde decode the usual fields through a private remote view of the same
// declaration, then check the companion ID on just the reviewed shapes.
macro_rules! reviewed_comment_pair {
    ($wire_name:literal, $review:ident => $paired:ident,
     $(#[$doc:meta])* pub struct $name:ident {
         $($(#[$attr:meta])* pub $field:ident: $ty:ty,)*
     }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Serialize, Default)]
        pub struct $name {
            $($(#[$attr])* pub $field: $ty,)*
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                #[derive(Deserialize)]
                #[serde(remote = $wire_name, rename = $wire_name)]
                struct Fields {
                    $($(#[$attr])* $field: $ty,)*
                }

                let value = Fields::deserialize(d)?;
                if value.$review.is_some()
                    && !value.$paired.as_deref().is_some_and(crate::comments::valid_id)
                {
                    return Err(serde::de::Error::custom(concat!(
                        stringify!($review), " requires a bounded nonempty ", stringify!($paired)
                    )));
                }
                Ok(value)
            }
        }
    };
}

'''
_RUST_REVIEW = '''/// Exact discussion target observed for an original channel post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentReview {
    /// Discussion chat returned by the original replies read.
    #[serde(deserialize_with = "crate::comments::deserialize_id")]
    pub thread_chat_id: Id,
    /// Discussion message that roots replies to the original channel post.
    #[serde(deserialize_with = "crate::comments::deserialize_id")]
    pub root_message_id: Id,
}

'''
_RUST_FIELDS = {
    "MessagesSendParams": (
        "comment_review", "comment_to", "deserialize_review", "Option<CommentReview>",
        "If supplied, the plugin must match both discussion IDs before sending the comment.",
    ),
    "RepliesListResult": (
        "thread_root_message_id", "thread_chat_id", "deserialize_root", "Option<Id>",
        "Native discussion root, when supported and paired with `thread_chat_id`.",
    ),
}


def strip_defs(defs):
    if defs.get("CommentReview") == _REVIEW_SCHEMA:
        del defs["CommentReview"]
    for method, (field, schema, companion) in _METHOD_FIELDS.items():
        definition = defs.get(method, {})
        properties = definition.get("properties", {})
        dependencies = definition.get("dependentSchemas", {})
        if (properties.get(field) == schema and definition.get("x-comments-validation") is True
                and dependencies.get(field) == {"required": [companion], "properties": {companion: _ID}}):
            del properties[field]
            del dependencies[field]
            if not dependencies:
                del definition["dependentSchemas"]
            del definition["x-comments-validation"]


def strip_class(node):
    if node.name == "CommentReview" and ast.dump(node) == _PY_REVIEW:
        return None
    if source := _PY_FIELDS.get(node.name):
        field = ast.dump(ast.parse(source).body[0])
        statements = [ast.dump(statement) for statement in node.body]
        if statements.count(field) == 1 and statements.count(_PY_MARKER) == 1:
            node.body = [statement for statement, shape in zip(node.body, statements, strict=True)
                         if shape not in (field, _PY_MARKER)]
    return node


def rust_view(text, name):
    if name != "methods":
        return text
    text = text.replace(_RUST_MACRO, "", 1).replace(_RUST_REVIEW, "", 1)
    for struct, (field, companion, decoder, field_type, doc) in _RUST_FIELDS.items():
        declaration = (
            f"    /// {doc}\n"
            '    #[serde(default, skip_serializing_if = "Option::is_none", '
            f'deserialize_with = "crate::comments::{decoder}")]\n'
            f"    pub {field}: {field_type},\n"
        )
        wrapper = (
            rf'^reviewed_comment_pair! \{{\n    "{struct}", {field} => {companion},\n'
            r'(?P<body>(?:    [^\n]*\n)+)\}\n'
        )

        def historical(match):
            body = dedent(match["body"])
            if body.count(declaration) != 1:
                return match[0]
            return body.replace(declaration, "", 1).replace(
                f"pub struct {struct} {{",
                "#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]\n"
                f"pub struct {struct} {{",
                1,
            )

        text = re.sub(wrapper, historical, text, count=1, flags=re.MULTILINE)
    return text
