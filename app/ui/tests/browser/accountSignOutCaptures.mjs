// First changed ADR0077 visible surfaces, collected by coherent Actions only.
export const accountSignOutCaptures=Object.freeze(Object.fromEntries(
 ["selection","original","warning-scope","warning-recovery","review","ack","unknown","pending","disabled"].map(surface=>[surface,{
  en:"account-sign-out-"+surface+"-en-desktop.png",ru:"account-sign-out-"+surface+"-ru-375.png",
 }]),
));
