// SPDX-License-Identifier: AGPL-3.0-only
//
// Sends the viewer to a phone or computer for what a remote is no good at, like
// creating an account or browsing the server's folders: the address, large enough to
// read across a room, and a code to scan. A loopback address reaches nothing but the
// server itself, so it gets no code and says so.

import { Row } from "@solidtv/solid/primitives";
import { Show, type JSX } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
import { color, radius, SCREEN, type, weight } from "../theme.js";
import QrCode from "$components/QrCode.js";

const WIDTH = 1440;
const QR = 360;
const TEXT = WIDTH - QR - 120;

const LOOPBACK = /^(localhost|127(\.\d+){3}|0\.0\.0\.0|\[::1?\])$/i;

/** Whether `url` only works on the machine it points at. */
export function isLoopback(url: string): boolean {
  const host = /^[a-z]+:\/\/(\[[^\]]*\]|[^/:]+)/i.exec(url)?.[1] ?? "";
  return LOOPBACK.test(host);
}

interface HandOffProps extends NodeProps {
  eyebrow: string;
  title: string;
  message: string;
  url: string;
  /** The space to center in, when it isn't the whole screen. */
  areaWidth?: number;
  /** Buttons, in a row that takes focus. */
  children: JSX.Element;
}

export default function HandOff(props: HandOffProps) {
  const local = () => isLoopback(props.url);
  return (
    <view {...props} x={((props.areaWidth ?? SCREEN.width) - WIDTH) / 2} y={(SCREEN.height - 700) / 2} width={WIDTH} height={700} forwardFocus={0}>
      <Row y={620} width={TEXT} height={80} gap={20} scroll="none">{props.children}</Row>
      <view width={TEXT} height={590} display="flex" flexDirection="column" gap={20} skipFocus>
        <text fontSize={type.caption} fontWeight={weight.semibold} color={color.text3} letterSpacing={3}>{props.eyebrow}</text>
        <text width={TEXT} contain="width" maxLines={2} lineHeight={68} fontSize={type.heading} fontWeight={weight.bold}>{props.title}</text>
        <text width={TEXT} contain="width" maxLines={3} lineHeight={42} fontSize={type.body} color={color.text2}>{props.message}</text>
        <text fontSize={type.caption} color={color.text3}>{local() ? "On the server itself, open" : "Scan the code, or open"}</text>
        <view width={TEXT} height={84} borderRadius={radius.m} color={color.accentSoft}>
          <text x={28} width={TEXT - 56} height={84} lineHeight={84} contain="both" maxLines={1} fontSize={type.title} fontWeight={weight.semibold} color={color.accent}>{props.url}</text>
        </view>
        <Show when={local()}>
          <text width={TEXT} contain="width" maxLines={2} lineHeight={36} fontSize={type.caption} color={color.text3}>That address only works on the server’s own machine. From a phone or computer, use the server’s address on your network.</text>
        </Show>
      </view>
      <Show when={!local()}>
        <QrCode x={WIDTH - QR} y={60} text={props.url} size={QR} />
        <text x={WIDTH - QR} y={QR + 76} width={QR} contain="width" textAlign="center" fontSize={22} color={color.text3}>Scan with your phone’s camera</text>
      </Show>
    </view>
  );
}
