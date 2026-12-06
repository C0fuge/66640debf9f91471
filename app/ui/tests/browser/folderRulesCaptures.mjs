// First changed ADR0076 surfaces, collected only by coherent cloud browser checks.
export const folderRulesCaptures=Object.freeze(Object.fromEntries(
 ["selection","categories","states","review","ack","unknown","pending"].map(surface=>[surface,{
  en:`folder-rules-${surface}-en-desktop.png`,ru:`folder-rules-${surface}-ru-375.png`,
 }]),
));
