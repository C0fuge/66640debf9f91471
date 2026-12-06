"""API1.16 sign-out syntax/correlation; DTOs never grant cleanup authority."""
from __future__ import annotations

import dataclasses
import json
from typing import Any
from collections.abc import Mapping
from .wire import DecodeError
from .group_join import _closed, _fail, _text, _wire_id, raw_members
from .profile_update import _raw
from .chat_leave import _proof
from .folder_rules import _result_value

MAX_BYTES = 131072
MAX_FRAME_BYTES = MAX_BYTES + 4096
MAX_TEXT_BYTES = 4096
CLEANUP_KEYS = ("api_hash", "proxy_username", "proxy_password")
CAPABILITY = {"review_profile":1,"scope":"current_authorization",
              "local_suspend":"disable_cleanup_on_ack","future_auth_token":"discard"}


def _account(value: Any, path: str) -> None:
    _text(value,path,256,safe=False)
    if not value or "\0" in value: _fail(path,"invalid sign-out account")


def validate_wire(name: str, value: Any, path: str = "") -> None:
    sub = lambda k: f"{path}.{k}" if path else k
    if name in {"SignOutReview","SignOutAck","SignOutCleanup"}:
        _closed(value,{"proof_id","read_id"} | ({"version"} if name=="SignOutAck" else set())
                | ({"final_id"} if name=="SignOutCleanup" else set()),path)
        if not _proof(value["proof_id"]): _fail(sub("proof_id"),"invalid original sign-out proof")
        _wire_id(value["read_id"])
        if name=="SignOutCleanup": _wire_id(value["final_id"])
        if name=="SignOutAck" and (type(value["version"]) is not int or value["version"]!=1):
            _fail(path,"unsupported sign-out version")
    elif name in {"SignOutReadParams","SignOutProfileParams","SignOutSecretsDeleteParams"}:
        _closed(value,{"account_id"} | ({"review"} if name=="SignOutProfileParams" else set())
                | ({"key","sign_out"} if name=="SignOutSecretsDeleteParams" else set()),path)
        _account(value["account_id"],sub("account_id"))
        if name=="SignOutProfileParams": validate_wire("SignOutReview",value["review"],sub("review"))
        if name=="SignOutSecretsDeleteParams":
            if type(value["key"]) is not str or value["key"] not in CLEANUP_KEYS: _fail(sub("key"),"unsupported sign-out runtime key")
            validate_wire("SignOutCleanup",value["sign_out"],sub("sign_out"))
            # Host alone checks captured original key subset, owner and generation.
    elif name=="SignOutSelf":
        _closed(value,{"user_id","display_name"},path)
        uid=value["user_id"]
        if (type(uid) is not str or not 1<=len(uid)<=19 or not uid.isascii()
                or not uid.isdigit() or uid[0]=="0" or int(uid)>9223372036854775807):
            _fail(sub("user_id"),"invalid original human ID")
        _text(value["display_name"],sub("display_name"),MAX_TEXT_BYTES,blank=False)
    elif name=="SignOutPreviewResult":
        _closed(value,{"version","can_sign_out","self","proof_id","read_id"},path)
        if type(value["version"]) is not int or value["version"]!=1 or type(value["can_sign_out"]) is not bool:
            _fail(path,"invalid sign-out version/flag")
        if value["can_sign_out"]:
            validate_wire("SignOutSelf",value["self"],sub("self"))
            validate_wire("SignOutReview",{k:value[k] for k in ("proof_id","read_id")},path)
        elif any(value[k] is not None for k in ("self","proof_id","read_id")):
            _fail(path,"incoherent unavailable sign-out preview")
        if len(json.dumps(value,ensure_ascii=False,separators=(",",":"),allow_nan=False).encode())>MAX_BYTES:
            _fail(path,"sign-out result exceeds byte cap")
    elif name=="SignOutCapabilityParams":
        _closed(value,set(CAPABILITY),path)
        if (type(value["review_profile"]) is not int or value["review_profile"]!=1
                or any(type(value[k]) is not str or value[k]!=v for k,v in CAPABILITY.items() if k!="review_profile")):
            _fail(path,"unsupported sign-out declaration")
    elif name=="SignOutProfileResult":
        _closed(value,{"sign_out"},path)
        validate_wire("SignOutAck",value["sign_out"],sub("sign_out"))
    else: raise TypeError("unknown sign-out contract")


def decode_json(cls: type, text: str) -> Any:
    from .wire import from_wire
    if not getattr(cls,"__wire_sign_out__",False): raise TypeError("only sign-out contracts accepted")
    return from_wire(cls,_raw(text,MAX_BYTES))


def _callback_id(value: Any) -> None:
    if not ((type(value) is int and -9223372036854775808<=value<=9223372036854775807) or type(value) is str and value):
        _fail("id","invalid callback RequestId")


def _envelope(text: str, key: str, method: str | None=None, *, callback: bool=False) -> dict[str,Any]:
    value=_raw(text,MAX_FRAME_BYTES)
    _closed(value,{"jsonrpc","id",key} | ({"method"} if method else set()))
    if value["jsonrpc"]!="2.0" or method is not None and value["method"]!=method: _fail("","invalid original sign-out envelope")
    (_callback_id if callback else _wire_id)(value["id"])
    bodies=[v for k,v in raw_members(text) or [] if k==key]
    if len(bodies)!=1 or len(bodies[0].encode())>MAX_BYTES: _fail(key,"missing/oversized original sign-out body")
    return value


def decode_profile_request(text: str) -> dict[str,Any]:
    value=_envelope(text,"params","account.sign_out");validate_wire("SignOutProfileParams",value["params"]);return value


def decode_read_request(text: str) -> dict[str,Any]:
    value=_envelope(text,"params","account.preview_sign_out");validate_wire("SignOutReadParams",value["params"]);return value


def decode_cleanup_request(text: str) -> dict[str,Any]:
    value=_envelope(text,"params","secrets.delete",callback=True);validate_wire("SignOutSecretsDeleteParams",value["params"]);return value


def decode_profile_result(text: str) -> Any:
    from .types import SignOutProfileResult
    return decode_json(SignOutProfileResult,text)


def decode_profile_response(text: str) -> dict[str,Any]:
    value=_envelope(text,"result");validate_wire("SignOutProfileResult",value["result"]);return value


def decode_matching_profile_response(text: str, final_id: int, review: Any) -> dict[str,Any]:
    value=decode_profile_response(text);_wire_id(final_id)
    review=dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
    validate_wire("SignOutReview",review)
    if value["id"]!=final_id or any(value["result"]["sign_out"][k]!=v for k,v in review.items()): _fail("","original sign-out final tuple mismatch")
    return value


def decode_read_response(text: str, read_id: int) -> Any:
    from .types import SignOutPreviewResult
    from .wire import from_wire
    value=_envelope(text,"result");_wire_id(read_id);result=from_wire(SignOutPreviewResult,value["result"])
    if value["id"]!=read_id or result.can_sign_out and result.read_id!=read_id: _fail("read_id","original sign-out read ID mismatch")
    return result


def request_admission(text: str) -> tuple[Any,bool] | None:
    """Deny-only selectors across original ancestors; never a cleanup grant."""
    fields=raw_members(text)
    if fields is None: return None
    methods=[json.loads(v) for k,v in fields if k=="method"]
    read="account.preview_sign_out" in methods
    review=any(k=="params" and any(n=="review" for n,_ in raw_members(v) or []) for k,v in fields)
    cleanup=any(k=="params" and any(n=="sign_out" for n,_ in raw_members(v) or []) for k,v in fields)
    final="account.sign_out" in methods and review
    callback="secrets.delete" in methods and cleanup
    if not (read or final or callback): return None
    ids=[json.loads(v) for k,v in fields if k=="id"];rid=ids[-1] if ids else None
    try:
        (decode_read_request if read else decode_profile_request if final else decode_cleanup_request)(text)
        return rid,True
    except (DecodeError,ValueError,RecursionError): return rid,False


def capture_call(method: str, request_id: Any, params: dict) -> dict | None:
    """Detached scalar correlation captured before registered handlers await."""
    if method not in {"account.preview_sign_out","account.sign_out"}: return None
    import copy
    return {"preview":method=="account.preview_sign_out","profile":method=="account.sign_out" and "review" in params,
            "read_id":request_id,"review":copy.deepcopy(params.get("review"))}


def normalize_result(value: Any, *, preview: bool, profile: bool=False, read_id: int | None=None, review: Any=None) -> Any:
    """Check before broad Empty/null omission; an ACK is not runtime completion."""
    from .types import SignOutProfileResult,SignOutPreviewResult,SignOutAck
    from .wire import from_wire
    if not preview and not profile:
        fields=((f.name,None) for f in dataclasses.fields(value)) if dataclasses.is_dataclass(value) and not isinstance(value,type) else value.items() if isinstance(value,Mapping) else ()
        if not any(key=="sign_out" for key,_ in fields): return value
    raw=_result_value(value)
    if preview:
        result=from_wire(SignOutPreviewResult,raw);_wire_id(read_id)
        if result.can_sign_out and result.read_id!=read_id: _fail("read_id","original sign-out read ID mismatch")
        return result
    if profile:
        result=from_wire(SignOutProfileResult,raw)
        original=dataclasses.asdict(review) if dataclasses.is_dataclass(review) else review
        validate_wire("SignOutReview",original)
        if any(raw["sign_out"][k]!=v for k,v in original.items()): _fail("sign_out","original tuple mismatch")
        return result
    if isinstance(raw,dict) and raw.get("sign_out") is not None: return {**raw,"sign_out":from_wire(SignOutAck,raw["sign_out"])}
    return value


def declarations_supported(initialize_api: str, plugin_api: str, capabilities: dict, methods: Any) -> bool:
    import re
    def version(value):
        if type(value) is not str: return False
        m=re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:[-+].*)?",value)
        if not m: return False
        parts=[int(m[n]) for n in (1,2,3)]
        return all(n<=18446744073709551615 for n in parts) and parts[0]==1 and parts[1]>=16
    try:
        if not (version(initialize_api) and version(plugin_api) and type(capabilities) is dict
                and capabilities.get("sign_out.preview") is True and isinstance(methods,(list,tuple,set,frozenset,dict))
                and all(m in methods for m in ("account.preview_sign_out","account.sign_out"))): return False
        validate_wire("SignOutCapabilityParams",_result_value(capabilities.get("sign_out")));return True
    except (DecodeError,ValueError,TypeError): return False
