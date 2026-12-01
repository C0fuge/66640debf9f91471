import type { MessageKey } from "../../i18n";
export const joinRequestOperationLabels={approve:"Approve join request",decline:"Decline join request"} as const satisfies Record<"approve"|"decline",MessageKey>;
export const joinRequestMeanings={approve:"Approval admits this person to the group.",decline:"Decline dismisses this request. It does not ban this person or prevent a future request."} as const satisfies Record<"approve"|"decline",MessageKey>;
