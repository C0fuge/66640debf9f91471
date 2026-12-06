// First changed ADR0075 surfaces only. Collected by coherent cloud browser checks.
export const pinnedOrderCaptures = Object.freeze(Object.fromEntries(
  ["move","review","pending","unknown","ack"].map(surface => [surface, {
    en: `pinned-order-${surface}-en-desktop.png`, ru: `pinned-order-${surface}-ru-375.png`,
  }]),
));
