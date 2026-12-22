using HarmonyLib;

namespace Lcmm.NavigatorBridge
{
    /// <summary>
    /// The ship's radar only renders while its monitor is visible to the local player.
    /// While a Navigator Radar window is connected, keep the map camera rendering anyway.
    /// </summary>
    [HarmonyPatch(typeof(ManualCameraRenderer), "MeetsCameraEnabledConditions")]
    internal static class MapCameraPatch
    {
        private static readonly AccessTools.FieldRef<ManualCameraRenderer, bool> PlayerIsInCaves =
            AccessTools.FieldRefAccess<ManualCameraRenderer, bool>("playerIsInCaves");

        [HarmonyPrefix]
        private static bool Prefix(ManualCameraRenderer __instance, ref bool __result)
        {
            var server = Plugin.Server;
            if (server == null || !server.HasViewer)
                return true;
            var round = StartOfRound.Instance;
            if (round == null || round.mapScreen != __instance || __instance.cam != __instance.mapCamera)
                return true;
            // The original sets the lost-signal overlay while the map is on; mirror that state.
            if (__instance.LostSignalUI != null)
                __instance.LostSignalUI.SetActive(PlayerIsInCaves(__instance));
            __result = true;
            return false;
        }
    }
}
