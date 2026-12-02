import type { CoreClient } from "../../src/core";
const unsupported=async():Promise<never>=>{throw {code:"unsupported"};};
// Older synthetic peers remain unavailable; these stubs advertise no capability.
export const noGroupCreate:Pick<CoreClient,"reviewGroupJoin"|"joinGroupByLink"|"openJoinedGroup"|"readGroupCreateChoices"|"reviewGroupCreate"|"createGroup"|"openCreatedGroup">={reviewGroupJoin:unsupported,joinGroupByLink:unsupported,openJoinedGroup:unsupported,readGroupCreateChoices:unsupported,reviewGroupCreate:unsupported,createGroup:unsupported,openCreatedGroup:unsupported};
