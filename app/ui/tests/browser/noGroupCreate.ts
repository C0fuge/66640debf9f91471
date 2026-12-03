import type { CoreClient } from "../../src/core";
const unsupported=async():Promise<never>=>{throw {code:"unsupported"};};
// Older synthetic peers remain unavailable; these stubs advertise no capability.
export const noGroupCreate:Pick<CoreClient,"reviewClearHistory"|"clearHistory"|"clearHistoryStatus"|"reviewGroupJoin"|"joinGroupByLink"|"openJoinedGroup"|"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup">={reviewClearHistory:unsupported,clearHistory:unsupported,clearHistoryStatus:unsupported,reviewGroupJoin:unsupported,joinGroupByLink:unsupported,openJoinedGroup:unsupported,readGroupCreateChoices:unsupported,reviewGroupCreate:unsupported,createGroup:unsupported,openCreatedGroup:unsupported};
