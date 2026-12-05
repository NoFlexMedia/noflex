// SPDX-License-Identifier: AGPL-3.0-only
//
// Picking photos on a timeline: one at a time, ranges, whole days, and a
// long press dragged across them.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/selection.dart';

const order = ['a', 'b', 'c', 'd', 'e', 'f'];

void main() {
  test('a tap picks, and a second unpicks', () {
    final selection = PhotoSelection()..toggle('b', order);
    expect(selection.ids.value, {'b'});
    expect(selection.active.value, isTrue);
    selection.toggle('b', order);
    expect(selection.active.value, isFalse);
  });

  test('a range picks everything since the last one picked', () {
    final selection = PhotoSelection()
      ..toggle('b', order)
      ..toggle('e', order, range: true);
    expect(selection.ids.value, {'b', 'c', 'd', 'e'});
    // Backwards too, from the new anchor.
    selection.toggle('a', order, range: true);
    expect(selection.ids.value, {'a', 'b', 'c', 'd', 'e'});
  });

  test('a day picks all of it, or unpicks it once it’s all picked', () {
    final selection = PhotoSelection()..toggle('a', order);
    selection.toggleAll(['a', 'b', 'c']);
    expect(selection.ids.value, {'a', 'b', 'c'});
    selection.toggleAll(['a', 'b', 'c']);
    expect(selection.ids.value, isEmpty);
  });

  test('dragging picks what it passes, and gives back what it leaves', () {
    final selection = PhotoSelection()..toggle('f', order);
    selection.startDrag('b');
    expect(selection.ids.value, {'b', 'f'});
    selection.dragTo('e', order);
    expect(selection.ids.value, {'b', 'c', 'd', 'e', 'f'});
    // Back toward where it started: what it left goes back as it was.
    selection.dragTo('c', order);
    expect(selection.ids.value, {'b', 'c', 'f'});
    // And past it the other way.
    selection.dragTo('a', order);
    expect(selection.ids.value, {'a', 'b', 'f'});
    selection.endDrag();
    expect(selection.dragging, isFalse);
    // Once it's over, nothing more moves.
    selection.dragTo('e', order);
    expect(selection.ids.value, {'a', 'b', 'f'});
  });

  test('a drag from a picked photo unpicks', () {
    final selection = PhotoSelection()..toggleAll(['b', 'c', 'd', 'e']);
    selection.startDrag('c');
    expect(selection.ids.value, {'b', 'd', 'e'});
    selection.dragTo('e', order);
    expect(selection.ids.value, {'b'});
  });

  test('photos that leave the view leave the selection', () {
    final selection = PhotoSelection()..toggleAll(['a', 'b', 'c']);
    selection.forget(['b', 'z']);
    expect(selection.ids.value, {'a', 'c'});
    selection.clear();
    expect(selection.size.value, 0);
  });
}
