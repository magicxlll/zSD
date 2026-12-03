import alertTriangle from "@tabler/icons/outline/alert-triangle.svg?raw";
import arrowDown from "@tabler/icons/outline/arrow-down.svg?raw";
import arrowUp from "@tabler/icons/outline/arrow-up.svg?raw";
import bluetooth from "@tabler/icons/outline/bluetooth.svg?raw";
import bolt from "@tabler/icons/outline/bolt.svg?raw";
import chartBar from "@tabler/icons/outline/chart-bar.svg?raw";
import check from "@tabler/icons/outline/check.svg?raw";
import copy from "@tabler/icons/outline/copy.svg?raw";
import deviceTablet from "@tabler/icons/outline/device-tablet.svg?raw";
import download from "@tabler/icons/outline/download.svg?raw";
import focus2 from "@tabler/icons/outline/focus-2.svg?raw";
import gripVertical from "@tabler/icons/outline/grip-vertical.svg?raw";
import layoutGrid from "@tabler/icons/outline/layout-grid.svg?raw";
import layoutList from "@tabler/icons/outline/layout-list.svg?raw";
import login from "@tabler/icons/outline/login.svg?raw";
import maximize from "@tabler/icons/outline/maximize.svg?raw";
import minus from "@tabler/icons/outline/minus.svg?raw";
import pencil from "@tabler/icons/outline/pencil.svg?raw";
import pin from "@tabler/icons/outline/pin.svg?raw";
import pinned from "@tabler/icons/outline/pinned.svg?raw";
import playerPlay from "@tabler/icons/outline/player-play.svg?raw";
import plugConnected from "@tabler/icons/outline/plug-connected.svg?raw";
import plus from "@tabler/icons/outline/plus.svg?raw";
import refresh from "@tabler/icons/outline/refresh.svg?raw";
import search from "@tabler/icons/outline/search.svg?raw";
import server from "@tabler/icons/outline/server.svg?raw";
import shieldCheck from "@tabler/icons/outline/shield-check.svg?raw";
import terminal2 from "@tabler/icons/outline/terminal-2.svg?raw";
import trash from "@tabler/icons/outline/trash.svg?raw";
import x from "@tabler/icons/outline/x.svg?raw";

const RAW_ICONS = {
  alertTriangle,
  arrowDown,
  arrowUp,
  bluetooth,
  bolt,
  chartBar,
  check,
  copy,
  download,
  einkDisplay: deviceTablet,
  focus2,
  gripVertical,
  layoutGrid,
  layoutList,
  login,
  maximize,
  minus,
  pencil,
  pin,
  pinned,
  playerPlay,
  plugConnected,
  plus,
  refresh,
  search,
  server,
  shieldCheck,
  terminal2,
  trash,
  x,
} as const;

export type IconName = keyof typeof RAW_ICONS;

export function icon(name: IconName, extraClass = ""): string {
  const cls = extraClass ? `ui-icon ${extraClass}` : "ui-icon";
  return RAW_ICONS[name].replace(
    "<svg ",
    `<svg aria-hidden="true" focusable="false" class="${cls}" `
  );
}
