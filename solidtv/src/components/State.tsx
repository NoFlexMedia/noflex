// SPDX-License-Identifier: AGPL-3.0-only
//
// Every state is designed: what happened, and the next step.

import { Row } from "@solidtv/solid/primitives";
import { createContext, Show, useContext } from "solid-js";
import type { NodeProps } from "@solidtv/solid";
import { focusNavigation, handFocusOn } from "$lib/focus.js";
import { isConnectionError } from "$lib/graphql.js";
import type { IconName } from "$lib/icons.generated.js";
import { color, radius, SCREEN, type, weight } from "../theme.js";
import Button from "$components/Button.js";
import Icon from "$components/Icon.js";

export const ChangeServerContext = createContext<() => boolean>();

interface StateProps extends NodeProps {
  kind?: "empty" | "error";
  icon?: IconName;
  title: string;
  message?: string;
  action?: () => void;
  actionLabel?: string;
  /** At startup even an unexpected response can mean the address is wrong. */
  offerChangeServer?: boolean;
  /** The space to center in, when it isn't the whole screen. */
  areaWidth?: number;
}

export default function State(props: StateProps) {
  const requestChangeServer = useContext(ChangeServerContext);
  const error = () => props.kind === "error";
  const canChangeServer = () => !!requestChangeServer && error() && (props.offerChangeServer || isConnectionError(props.message));
  const area = () => props.areaWidth ?? SCREEN.width;
  const WIDTH = 900;
  const x = () => (area() - WIDTH) / 2;
  const actionLabel = () => props.actionLabel ?? "Try again";
  const BUTTON = 280;
  const GAP = 24;
  const buttons = () => (canChangeServer() ? 2 : 1);
  const rowWidth = () => BUTTON * buttons() + GAP * (buttons() - 1);
  return (
    // With nothing to do here, focus waits in the navigation rather than on nothing visible.
    <view {...props} x={x()} y={SCREEN.height / 2 - 220} width={WIDTH} height={440} forwardFocus={props.action ? 3 : focusNavigation}>
      <view x={WIDTH / 2 - 56} width={112} height={112} borderRadius={radius.xl} color={error() ? color.dangerSoft : color.surface2}>
        <Icon name={props.icon ?? (error() ? "warning-circle" : "sparkle")} size={56} x={28} y={28} color={error() ? color.danger : color.text2} />
      </view>
      <text y={140} width={WIDTH} contain="width" textAlign="center" fontSize={type.title} fontWeight={weight.semibold}>{props.title}</text>
      <text y={204} width={WIDTH} contain="width" textAlign="center" maxLines={3} lineHeight={42} fontSize={type.body} color={color.text2}>{props.message ?? ""}</text>
      <Show when={props.action}>
        <Row y={340} x={(WIDTH - rowWidth()) / 2} width={rowWidth()} height={64} gap={GAP} scroll="none">
          <Button width={BUTTON} label={actionLabel()} kind="primary" onEnter={() => { props.action?.(); return true; }} />
          <Show when={canChangeServer()}>
            <Button width={BUTTON} label="Change server" onEnter={requestChangeServer} onDestroy={handFocusOn} />
          </Show>
        </Row>
      </Show>
    </view>
  );
}
