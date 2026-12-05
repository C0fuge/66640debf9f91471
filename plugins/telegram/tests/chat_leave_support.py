"""Bounded synthetic diagnostics; never alters an original support decision."""
import ast
import copy
import hashlib
import inspect
import sys
import textwrap
from contextlib import contextmanager
from telegram_plugin import chat_leave as leave,chat_leave_wire as wire
from telegram_plugin.chat_leave_boundary import Boundary


def diagnostics(plugin,original_supported=None):
    # Evaluate the real source conjunction, not a second hand-maintained gate.
    # Only booleans, stable gate numbers and static function names are returned;
    # never parameters, paths, account/peer data, raw frames or exception text.
    original_supported=original_supported or leave.supported
    node=ast.parse(textwrap.dedent(inspect.getsource(original_supported))).body[0]
    result=next(n for n in node.body if isinstance(n,ast.Return)).value
    assert isinstance(result,ast.BoolOp) and isinstance(result.op,ast.And)
    env=dict(vars(leave));env.update(plugin=plugin,advertising=True,Boundary=Boundary,
        init=plugin.init_params,original=getattr(plugin,'_chat_leave_initialize',None),
        boundary=getattr(plugin,'_chat_leave_boundary',None),caps=dict(plugin.capabilities))
    env['caps']['chat.leave']=copy.deepcopy(leave.CAPABILITY)
    out={}
    for index,term in enumerate(result.values):
        try:out[f'g{index:02}']=bool(eval(compile(ast.Expression(term),'<synthetic-leave-support>','eval'),env,env))
        except Exception as error:out[f'g{index:02}']=type(error).__name__
    out['pins']={name:bool(module.pinned()) for name,module in (
        ('raw',wire.raw_transport),('base',wire.base),('join',wire.joining),('clear',wire.clear),('own',wire.own))}
    out['new_sources']=wire._SOURCES_VALID
    if not wire._SOURCES_VALID:
        out['source_mismatch']=[]
        for cls,cid,name,sha in wire._PINS:
            try:matches=hashlib.sha256(inspect.getsource(wire._source_implementation(cls,name)).encode()).hexdigest()==sha
            except (OSError,TypeError,AttributeError):matches=False
            if not matches and len(out['source_mismatch'])<4:out['source_mismatch'].append(cls.__name__+'.'+name)
    out['aliases']=all(getattr(ns,name,None) is cls for ns,name,cls in wire._ALIASES)
    out['implementations']=all(cls.CONSTRUCTOR_ID==cid and wire.tlobjects.get(cid) is cls
        and wire._fn(getattr(cls,name)) is fn and fn.__code__ is code for cls,cid,name,fn,code in wire._IMPLEMENTATIONS)
    out['rights_readers']=wire._rights_pinned()
    out['message_constructors']=wire._message_pinned()
    out['implementation_mismatch']=[]
    for cls,cid,name,fn,code in wire._IMPLEMENTATIONS:
        components={'constructor':cls.CONSTRUCTOR_ID==cid,'registry':wire.tlobjects.get(cid) is cls,
            'function':wire._fn(getattr(cls,name)) is fn,'code':fn.__code__ is code}
        if not all(components.values()) and len(out['implementation_mismatch'])<4:
            out['implementation_mismatch'].append({'member':cls.__name__+'.'+name,**components})
    out['handler_mismatch']=[name for name,attr,fn,code in leave._HANDLERS or ()
        if plugin._handlers.get(name)!=attr or getattr(getattr(plugin,attr,None),'__func__',None) is not fn or fn.__code__ is not code][:8]
    out['bridges']={name:bool(boundary is not None and boundary.live()) for name,boundary in (
        ('clear',getattr(plugin,'_clear_boundary',None)),('photo',getattr(plugin,'_profile_photo_boundary',None)),
        ('leave',getattr(plugin,'_chat_leave_boundary',None)))}
    return out


@contextmanager
def observe_advertisement(plugin):
    # Transparent test-only observer: call the exact original predicate and
    # return its unchanged boolean, then restore it before ordinary read/final.
    original=leave.supported;observed={}
    def probe(current,*,advertising=False):
        accepted=original(current,advertising=advertising)
        if current is plugin and advertising:
            observed['accepted']=accepted
            if not accepted:observed['gates']=diagnostics(plugin,original)
        return accepted
    leave.supported=probe
    try:yield observed
    finally:leave.supported=original


@contextmanager
def observe_read():
    # Test-only exception observer. Original callables, results and exceptions
    # stay untouched; emit only static stage/class names and source line numbers.
    original=sys.gettrace();observed=[]
    codes={fn.__code__:fn.__name__ for fn in (leave.Guard.check,leave.self_user,
        leave.auxiliaries,leave.input_peer,leave.entity_facts,leave.membership,
        leave.observation,leave.issue,wire.validate,wire._message_shape,wire.raw_transport.raw)}
    classes=set(wire.base._SHAPES)|set(wire.joining._SHAPES)|set(wire.clear._SHAPES)|set(wire.photo._FIELDS)|set(wire._EXTRA)
    def trace(frame,event,arg):
        if event=='exception' and frame.f_code in codes and len(observed)<24:
            kind=arg[0]
            if kind not in (StopIteration,StopAsyncIteration,GeneratorExit):
                value={'stage':codes[frame.f_code],'line':frame.f_lineno,'exception':kind.__name__}
                if frame.f_code is wire.validate.__code__:
                    cls=type(frame.f_locals.get('item'))
                    value['constructor']=cls.__name__ if cls in classes else 'outside_finite_classes'
                observed.append(value)
        return trace
    sys.settrace(trace)
    try:yield observed
    finally:sys.settrace(original)
