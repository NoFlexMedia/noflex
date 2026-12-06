// SPDX-License-Identifier: AGPL-3.0-only
//
// The navigation and the page beside it. TVs have one Back key, doing double duty:
// from a title it goes back; from a destination it opens the navigation; from the
// navigation it goes Home; from Home's navigation it leaves the app. Left is the
// other way in, for whatever a page doesn't take itself.

import { useLocation, useNavigate } from "@solidjs/router";
import { makeEventListener } from "@solid-primitives/event-listener";
import { activeElement, type ElementNode } from "@solidtv/solid";
import { createComputed, createEffect, on, type ParentProps } from "solid-js";
import { arrive, leaveBack, noteFocus, setNavigation, settle } from "$lib/focus.js";
import { flight, launchBack, setMorphRoot } from "$lib/morph.js";
import { richMotion } from "$lib/motion.js";
import { ui } from "$lib/ui.js";
import { ease, SCREEN } from "../theme.js";
import CardMenu from "$components/CardMenu.js";
import Morph from "$components/Morph.js";
import Nav from "$components/Nav.js";

const ENTER = { duration: 260, easing: ease.out };
const ENTER_RISE = 12;

// The routes `index.tsx` keeps alive, which come back with their own focus.
const KEPT_ALIVE = /^\/(browse\/[^/]+)?$/;

export default function Shell(props: ParentProps) {
  const navigate = useNavigate();
  const location = useLocation();
  let nav: ElementNode | undefined;
  let page: ElementNode | undefined;
  let lastFocused: ElementNode | undefined;
  let backing = false;

  // A kept-alive page leaves `page.children` while hidden but keeps its `parent`.
  function within(element: ElementNode): "showing" | "hidden" | "outside" {
    let node: ElementNode | undefined = element;
    while (node && node.parent !== page) node = node.parent;
    if (!node) return "outside";
    return page!.children.indexOf(node) >= 0 ? "showing" : "hidden";
  }

  function focusPage() {
    if (lastFocused && !lastFocused.destroyed && within(lastFocused) === "showing") lastFocused.setFocus();
    else page?.setFocus();
  }

  // Tracked here rather than when the nav opens, since a pointer reaches the nav without
  // asking. And a hidden page whose data has just arrived autofocuses like any other,
  // which would leave the keys working somewhere nobody can see.
  createEffect(on(activeElement, (element) => {
    if (!element || element.destroyed) return;
    const place = within(element as ElementNode);
    if (place === "showing") { lastFocused = element as ElementNode; noteFocus(lastFocused); }
    else if (place === "hidden") focusPage();
  }));

  // Back finds the page's place again; anything else starts it at the top.
  createComputed(on(() => location.pathname + location.search, (path) => { arrive(path, backing); backing = false; }));
  // Ahead of focus handling any key, Back included: once the viewer presses one, nothing
  // arriving late moves them.
  makeEventListener(document as unknown as EventTarget, "keydown", settle, { capture: true });

  // A page with nothing to focus hands it here. One that's hidden takes nothing.
  setNavigation((from) => {
    const place = within(from);
    if (place === "outside") return false;
    if (place === "showing") nav?.setFocus();
    return true;
  });

  // Each page brings its own art, if it has any. Ahead of effects, or this would
  // clear what a page with its data already cached has just set.
  createComputed(on(() => location.pathname, () => { ui.backdrop = null; }, { defer: true }));
  // The web's page change: the new page fades in, settling up from just below.
  createEffect(on(() => location.pathname, () => {
    if (!page || !richMotion()) return;
    // A poster in flight measures where it lands as the page stands: it only fades.
    const rise = flight() ? 0 : ENTER_RISE;
    // Never quite 0: the renderer doesn't load or lay out what it wouldn't draw, so the
    // new page's text and art would only start once the fade was under way.
    page.alpha = 0.001;
    page.y = rise;
    page.animate({ alpha: 1, y: 0 }, ENTER).start();
  }, { defer: true }));

  const inNav = () => !!nav?.states.has("$focus");
  const atDestination = () => location.pathname.indexOf("/works/") !== 0 && !/\/all$/.test(location.pathname);

  function openNav(): boolean {
    if (inNav()) return false;
    nav?.setFocus();
    return true;
  }

  function closeNav(): boolean {
    if (!inNav()) return false;
    focusPage();
    return true;
  }

  function back(): boolean {
    if (inNav()) {
      // Unhandled, for App to leave.
      if (location.pathname === "/") return false;
      navigate("/");
      return true;
    }
    if (atDestination()) return openNav();
    backing = true;
    if (location.pathname.indexOf("/works/") === 0) launchBack();
    leaveBack((path) => KEPT_ALIVE.test(path));
    navigate(-1);
    return true;
  }

  return (
    <view ref={setMorphRoot} width={SCREEN.width} height={SCREEN.height} forwardFocus={1} onBack={back} onLeft={openNav} onRight={closeNav}>
      <Nav ref={(node: ElementNode) => { nav = node; }} onPicked={() => page?.setFocus()} />
      <view ref={(node: ElementNode) => { page = node; }} width={SCREEN.width} height={SCREEN.height} forwardFocus={0} children={props.children} />
      <Morph />
      <CardMenu />
    </view>
  );
}
