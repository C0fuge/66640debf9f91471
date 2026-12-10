import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { useLocale } from "../../i18n";

type Size = { width: number; height: number };
type Point = { x: number; y: number };
type View = Point & { zoom: number; turns: number };
const upright: View = { x: 0, y: 0, zoom: 1, turns: 0 };
const center: Point = { x: 0, y: 0 };
const maxZoom = 6;
const zoomStep = 1.5;

function imageBounds(image: Size, viewport: Size, view: View) {
  const quarterTurn = view.turns % 2 !== 0;
  const width = quarterTurn ? image.height : image.width;
  const height = quarterTurn ? image.width : image.height;
  const fit = Math.min(viewport.width / width, viewport.height / height);
  return {
    fit,
    x: Math.max(0, (width * fit * view.zoom - viewport.width) / 2),
    y: Math.max(0, (height * fit * view.zoom - viewport.height) / 2),
  };
}

const clampOffset = (offset: number, limit: number) => Math.min(limit, Math.max(-limit, offset));
function clampView(view: View, bounds: Point): View {
  const x = clampOffset(view.x, bounds.x), y = clampOffset(view.y, bounds.y);
  return x === view.x && y === view.y ? view : { ...view, x, y };
}

interface ImageProps {
  source: string;
  retainPlayer: (image: HTMLImageElement | null) => void;
  onError: () => void;
}

export function CachedImageCanvas({ source, retainPlayer, onError }: ImageProps) {
  const { t } = useLocale();
  const stage = useRef<HTMLDivElement>(null);
  const image = useRef<HTMLImageElement | null>(null);
  const drag = useRef<(Point & { pointer: number }) | null>(null);
  const [dragging, setDragging] = useState(false);
  const [natural, setNatural] = useState<Size | null>(null);
  const [viewport, setViewport] = useState<Size | null>(null);
  const [view, setView] = useState<View>(upright);
  const retain = useCallback((element: HTMLImageElement | null) => {
    image.current = element;
    retainPlayer(element);
  }, [retainPlayer]);

  function liveImage() {
    const node = image.current;
    return node?.getAttribute("src") === source && node.complete && node.naturalWidth > 0 && node.naturalHeight > 0 ? node : null;
  }
  function decoded() {
    const node = liveImage();
    if (node) setNatural({ width: node.naturalWidth, height: node.naturalHeight });
  }
  useLayoutEffect(() => {
    const canvas = stage.current!;
    function measure() {
      const width = canvas.clientWidth, height = canvas.clientHeight;
      setViewport(current => current?.width === width && current.height === height ? current : { width, height });
    }
    measure();
    decoded();
    const observer = new ResizeObserver(measure);
    observer.observe(canvas);
    return () => observer.disconnect();
  }, [source]);
  useLayoutEffect(() => {
    if (natural && viewport?.width && viewport.height) setView(current => clampView(current, imageBounds(natural, viewport, current)));
  }, [natural, viewport]);

  function change(update: (current: View) => View) {
    if (!natural || !viewport?.width || !viewport.height || !liveImage()) return;
    setView(current => {
      const next = update(current);
      return clampView(next, imageBounds(natural, viewport, next));
    });
  }
  function zoomBy(factor: number, anchor = center) {
    change(current => {
      const zoom = Math.min(maxZoom, Math.max(1, current.zoom * factor));
      if (zoom === current.zoom) return current;
      const ratio = zoom / current.zoom;
      return { ...current, zoom, x: anchor.x + (current.x - anchor.x) * ratio, y: anchor.y + (current.y - anchor.y) * ratio };
    });
  }
  function fit() { change(current => ({ ...current, ...center, zoom: 1 })); }
  function rotate() { change(current => ({ ...current, ...center, turns: (current.turns + 1) % 4 })); }
  function pan(x: number, y: number) { change(current => ({ ...current, x: current.x + x, y: current.y + y })); }

  const zoomed = view.zoom > 1;
  const ready = !!(natural && viewport?.width && viewport.height);
  useLayoutEffect(() => {
    if (!ready) return;
    const canvas = stage.current!;
    const dialog = canvas.closest("dialog");
    function key(event: KeyboardEvent) {
      if (event.defaultPrevented || event.altKey || event.metaKey || !liveImage()
        || event.target instanceof Element && event.target.closest("video,audio,input,textarea,select,[contenteditable=true]")) return;
      switch (event.key) {
        case "+": case "=": zoomBy(zoomStep); break;
        case "-": case "_": zoomBy(1 / zoomStep); break;
        case "0": fit(); break;
        case "r": case "R": if (event.ctrlKey || event.repeat) return; rotate(); break;
        default: return;
      }
      event.preventDefault();
    }
    function wheel(event: WheelEvent) {
      if (!liveImage() || !Number.isFinite(event.deltaY) || !Number.isFinite(event.deltaX)) return;
      const rect = canvas.getBoundingClientRect();
      const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? rect.height : 1;
      if (event.ctrlKey && event.deltaY !== 0) {
        const anchor = { x: event.clientX - rect.x - rect.width / 2, y: event.clientY - rect.y - rect.height / 2 };
        zoomBy(1.15 ** Math.max(-6, Math.min(6, -event.deltaY * unit / 120)), anchor);
      } else if (!event.ctrlKey && zoomed) {
        pan(-event.deltaX * unit, -event.deltaY * unit);
      } else return;
      event.preventDefault();
    }
    dialog?.addEventListener("keydown", key);
    canvas.addEventListener("wheel", wheel, { passive: false });
    return () => { dialog?.removeEventListener("keydown", key); canvas.removeEventListener("wheel", wheel); };
  }, [natural, viewport, ready, source, zoomed]);

  function endDrag(pointer: number) {
    if (drag.current?.pointer !== pointer) return;
    drag.current = null;
    setDragging(false);
  }
  const bounds = natural && viewport ? imageBounds(natural, viewport, view) : null;
  const style = ready && bounds && natural ? {
    width: natural.width * bounds.fit,
    height: natural.height * bounds.fit,
    transform: `translate(-50%, -50%) translate(${clampOffset(view.x, bounds.x)}px, ${clampOffset(view.y, bounds.y)}px) rotate(${-view.turns * 90}deg) scale(${view.zoom})`,
  } : undefined;
  return <>
    <div className="cached-image-controls" role="group" aria-label={t("Image controls")}>
      <button type="button" disabled={!ready || view.zoom === maxZoom} aria-keyshortcuts="=" onClick={() => zoomBy(zoomStep)}>{t("Zoom in")}</button>
      <button type="button" disabled={!ready || !zoomed} aria-keyshortcuts="-" onClick={() => zoomBy(1 / zoomStep)}>{t("Zoom out")}</button>
      <button type="button" disabled={!ready || !zoomed} aria-keyshortcuts="0" onClick={fit}>{t("Fit image")}</button>
      <button type="button" disabled={!ready} aria-keyshortcuts="R" onClick={rotate}>{t("Rotate left")}</button>
    </div>
    <div ref={stage} className="cached-image-canvas" data-zoomed={zoomed} data-dragging={dragging}
      onPointerDown={event => {
        if (!zoomed || !liveImage() || !event.isPrimary || event.button !== 0 || drag.current) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        drag.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY };
        setDragging(true);
        event.preventDefault();
      }}
      onPointerMove={event => {
        const previous = drag.current;
        if (previous?.pointer !== event.pointerId) return;
        drag.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY };
        pan(event.clientX - previous.x, event.clientY - previous.y);
      }}
      onPointerUp={event => endDrag(event.pointerId)} onPointerCancel={event => endDrag(event.pointerId)}
      onLostPointerCapture={event => endDrag(event.pointerId)}>
      <img ref={retain} src={source} alt={t("Saved image")} draggable={false} style={style} onLoad={decoded} onError={onError}/>
    </div>
  </>;
}
