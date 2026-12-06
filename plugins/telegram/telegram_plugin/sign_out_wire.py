"""Original layer233 current-authorization logout receive codec; no cleanup grant."""
import hashlib
import inspect
import struct
from telethon import functions, types as tl
from telethon.tl.alltlobjects import tlobjects
from . import pinned_order_wire as base

LOGGED_OUT = object()
_PINS = (
    (functions.auth.LogOutRequest, 0x3e72ba19, '_bytes', '6db8a9f06b164aa2830b1cbe6b3e4c2bbae91fc71a8e3247df7d83b66131407f'),
    (functions.auth.LogOutRequest, 0x3e72ba19, 'from_reader', 'd9ea07861f1f71068fe7a5eff4593ba197b195ddbe27ea7ab371392075608bf4'),
    (tl.auth.LoggedOut, 0xc3a2835f, '__init__', 'af067ee4547389b8c99d2ebe979018ea7ade9768fe7a083c087fc1bb76d3731b'),
    (tl.auth.LoggedOut, 0xc3a2835f, '_bytes', 'cb761066f77c051f56e73b89bb50022bee2f08fcd382b8325698f1521a0b4366'),
    (tl.auth.LoggedOut, 0xc3a2835f, 'from_reader', '0fa0e6b44894ddd58f4a049ed7ff9c0a57814573d20dd8c6977aefc6fa3e9e17'),
 )
_ALIASES = ((functions.auth,"LogOutRequest",functions.auth.LogOutRequest),(tl.auth,"LoggedOut",tl.auth.LoggedOut))
def _fn(value):return getattr(value,"__func__",value)
_IMPLEMENTATIONS=tuple((cls,cid,name,_fn(getattr(cls,name)),_fn(getattr(cls,name)).__code__) for cls,cid,name,_ in _PINS)
try:
    _SOURCES_VALID=all(hashlib.sha256(inspect.getsource(getattr(cls,name)).encode()).hexdigest()==sha for cls,cid,name,sha in _PINS)
except (OSError,TypeError,AttributeError):
    _SOURCES_VALID=False
def pinned():
    return (base.pinned() and _SOURCES_VALID
        and all(getattr(ns,name,None) is cls for ns,name,cls in _ALIASES)
        and all(cls.CONSTRUCTOR_ID==cid and tlobjects.get(cid) is cls
            and _fn(getattr(cls,name)) is fn and fn.__code__ is code
            for cls,cid,name,fn,code in _IMPLEMENTATIONS))
fail=base.fail
def prevalidate(data):
    if type(data) is not bytes or not 8<=len(data)<=8192:raise fail()
    cid,flags=struct.unpack_from("<II",data)
    if cid!=0xc3a2835f or flags&~1:raise fail()
    if not flags:
        if len(data)!=8:raise fail()
        return
    if len(data)<12:raise fail()
    n=data[8];prefix=1
    if n==254:n=int.from_bytes(data[9:12],"little");prefix=4
    elif n==255:raise fail()
    if n>4096 or prefix==4 and n<254:raise fail()
    end=8+prefix+n;total=end+(-(prefix+n)%4)
    if len(data)!=total or any(data[end:total]):raise fail()
def validate(value):
    if type(value) is functions.auth.LogOutRequest:
        if vars(value):raise fail()
        return value
    if type(value) is tl.auth.LoggedOut:
        if set(vars(value))!={"future_auth_token"}:raise fail()
        token=value.future_auth_token
        if token is not None and (type(token) is not bytes or len(token)>4096):raise fail()
        prevalidate(bytes(value));return value
    return base.validate(value)
