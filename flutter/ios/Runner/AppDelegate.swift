// SPDX-License-Identifier: AGPL-3.0-only
import Flutter
import UIKit
import workmanager_apple

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate {
  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    // Must match the Info.plist identifier and scheduleSmartSync. iOS treats the
    // hour as a floor and runs it when it sees fit.
    WorkmanagerPlugin.registerPeriodicTask(
      withIdentifier: "dev.noflex.app.smartDownloads",
      earliestBeginInSeconds: NSNumber(value: 60 * 60)
    )
    // Camera-roll backup; must match the Info.plist identifier and
    // schedulePhotoBackup, which asks again after each run.
    WorkmanagerPlugin.registerBGProcessingTask(withIdentifier: "dev.noflex.app.photoBackup")
    // Background tasks run in an engine of their own, which has no plugins
    // until they're registered with it: shared_preferences, path_provider,
    // photo_manager and background_downloader all answer from native code.
    WorkmanagerPlugin.setPluginRegistrantCallback { registry in
      GeneratedPluginRegistrant.register(with: registry)
    }
    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    // Whether backup may run when it's set to wait for charging.
    if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "NoFlexPower") {
      let power = FlutterMethodChannel(
        name: "dev.noflex.app/power", binaryMessenger: registrar.messenger())
      power.setMethodCallHandler { call, result in
        guard call.method == "isCharging" else {
          result(FlutterMethodNotImplemented)
          return
        }
        UIDevice.current.isBatteryMonitoringEnabled = true
        let state = UIDevice.current.batteryState
        result(state == .charging || state == .full)
      }
    }
  }
}
