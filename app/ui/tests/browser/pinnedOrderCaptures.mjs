// First changed ADR0075 surfaces only. Collected by coherent cloud browser checks.
export const pinnedOrderCaptures = Object.freeze(Object.fromEntries(
  ["move","review","pending","unknown","ack"].map(surface => [surface, {
    en: `pinned-order-${surface}-en-desktop.png`, ru: `pinned-order-${surface}-ru-375.png`,
  }]),
));
// Additional crops of the actual lower controls; the original captures stay intact.
export const pinnedOrderBottomCaptures = Object.freeze({
  move: "pinned-order-move-ru-375-bottom.png",
  review: "pinned-order-review-ru-375-bottom.png",
  ack: "pinned-order-ack-ru-375-bottom.png",
  pending: "pinned-order-pending-ru-375-bottom.png",
  unknown: "pinned-order-unknown-ru-375-bottom.png",
});
