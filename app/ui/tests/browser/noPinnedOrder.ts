// Other browser fixtures have no pinned-order account capability.
export const noPinnedOrder={
 reviewPinnedOrder:async()=>{throw Error("Unexpected pinned order read");},
 discardPinnedOrder:async()=>{throw Error("Unexpected pinned order cleanup");},
 reorderPinnedChats:async()=>{throw Error("Unexpected pinned order final");},
 pinnedOrderStatus:async()=>{throw Error("Unexpected pinned order status");},
};
