// SPDX-License-Identifier: AGPL-3.0-only
//
// Every generated enum carries `gUnknownEnumValue` (build.yaml), what a value
// from a newer server decodes to. It names nothing, so lists of choices leave
// it out.

import 'package:built_value/built_value.dart';

extension KnownEnumValues<T extends EnumClass> on Iterable<T> {
  Iterable<T> get known => where((value) => value.name != 'gUnknownEnumValue');
}
