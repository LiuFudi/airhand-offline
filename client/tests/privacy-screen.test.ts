import assert from "node:assert/strict";
import test from "node:test";
import {
  PRIVACY_REFRESH_RATES,
  PRIVACY_RESOLUTIONS,
  pickControllerDisplay,
  privacyScreenForSelection,
} from "../src/lib/privacy-screen.ts";

test("controller privacy mode uses native display refresh instead of the 60 Hz estimate", () => {
  const displays = [
    { width: 1920, height: 1080, hz: 60, primary: false },
    { width: 2560, height: 1440, hz: 144, primary: true },
  ];
  assert.deepEqual(pickControllerDisplay(displays, { width: 2560, height: 1440, hz: 60 }), {
    width: 2560, height: 1440, hz: 144,
  });
});

test("controller privacy mode falls back to the primary native display", () => {
  const displays = [
    { width: 1280, height: 720, hz: 60, primary: false },
    { width: 3840, height: 2160, hz: 120, primary: true },
  ];
  assert.deepEqual(pickControllerDisplay(displays, { width: 1920, height: 1080, hz: 60 }), {
    width: 3840, height: 2160, hz: 120,
  });
  assert.equal(pickControllerDisplay([], { width: 1920, height: 1080, hz: 60 }), null);
});

test("resolution and refresh rate are selected independently", () => {
  const resolution = PRIVACY_RESOLUTIONS.find((p) => p.id === "2560x1440")!;
  assert.ok(PRIVACY_REFRESH_RATES.includes(165));
  assert.deepEqual(privacyScreenForSelection(
    { resolution: resolution.id, refresh: "165" },
    { width: 1920, height: 1080, hz: 144 },
  ), { width: 2560, height: 1440, hz: 165 });
  assert.deepEqual(privacyScreenForSelection(
    { resolution: "1920x1080", refresh: "controller" },
    { width: 3840, height: 2160, hz: 240 },
  ), { width: 1920, height: 1080, hz: 240 });
});
