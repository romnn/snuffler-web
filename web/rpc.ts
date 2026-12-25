// The ids of the BridgeService rpcs, such as BridgeMethod.loadBytes for
// "/snuffler_web_proto.BridgeService/LoadBytes".
// Everything that takes a method takes a BridgeMethodId, so the bridge seam and the worker
// reject anything that is not a real rpc id at compile time.
export {
  BridgeActivity,
  BridgeMethod,
  type ActivityMeta,
  type BridgeMethodId,
} from "./proto/snuffler_web_proto/bridge_methods.js";
