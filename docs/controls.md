# Daily controls and sessions

Use [Devices & Modules](guide.md#device-support) to choose a specific connection. A receiver can expose different controls from a cable. Read the device first if the page offers **Read controls**. Close other controllers if a read fails or a setting changes back.

| What you want | How to do it |
| --- | --- |
| Prepare settings without touching hardware | Edit a local profile or choose **Save locally** where offered. |
| Change one live setting | Click the control, release the slider or save the assignment. Wait for confirmation before editing again. |
| Use a profile with the app closed | [Store a profile](guide.md#storing-profiles-on-the-device) on supported hardware. Confirm the destination slot and any new macro uploads. |
| Use a desktop effect, software remap or mixer | Start the relevant session and keep UnSynapsed running. Closing a window to the tray can leave a session active. |
| Compare saved and live values | Use the control’s **…** menu where available. **Load saved value** previews it. **Use device value** returns to the reading. **Save to profile** updates the local copy. |

## Lighting and displays

1. Open **Gamer Room**. Use **Design offline** to search for a device layout, or select a connected device.
2. Choose **New timeline** and **Add Effect**. Select the zones on the canvas. Drag the playhead to adjust timing and add colors. Reorder layers to change which effects appear on top.
3. Use **Play preview** to check the result. **Save** keeps the timeline locally. **Save as copy** preserves the original.
4. For hardware playback, choose the supported destination and start playback. Use **Stop** before handing lighting to another controller. A saved scene or offline layout alone does not establish hardware support.

Use **Import** to review a supported `.ChromaEffects` file or a local `.unsynapsed-lighting` backup. **Export** makes a local backup. [Wi-Fi lights and Hue](guide.md#add-wifi-device) use a separate local network connection.

**OLED and emote displays.** Preview the image, banner, animation or emote in the editor before replacing a slot. For a live source, check the displayed device and readings before you apply it. End the preview when finished. A receiver with a built-in display needs its own connection, even when its headset is wired.

## Headsets and speakers

- **Mic Preview** routes a connected microphone to your chosen headphones for up to a minute. Choose **Start mic preview** and speak. Select **Stop mic preview** or leave the Mic page to finish. Local preview effects apply to what you hear in this session.
- **Sound, EQ and Enhancement** depend on the device. An input source chooses what to listen to. An output selector routes sound to speakers or a headset. Changing a system default affects other apps and requires separate approval.
- **Surround** can use a second playback endpoint. Choose the front output, check channel assignment with **Test speakers** and **Test alignment**, then start playback. Stop the mixer before testing other audio routes.
- **Demo** lets you hear a local spatial mix with an individual speaker or the full layout. Open **Calibration** to reposition a supported speaker. This local renderer uses [MIT KEMAR measurements](https://sound.media.mit.edu/resources/KEMAR.html) by Bill Gardner and Keith Martin. It does not install THX or a virtual audio driver.

## Mixers

For a supported **Stream Mixer**, use **Add input**, choose the source and select distinct playback and stream outputs. **Link levels** moves both gains together. **Monitor Stream Mix** lets you hear the stream mix. Review the source and destination names with **Start mixer**. Choose **Start audio** to open the streams.

The **Audio Mixer** has a separate routing grid. Choose from Mic, Chat, Music, Game, Optical, Line In and System. Enable each input in the desired mix.

| Destination | Use |
| --- | --- |
| Playback Mix | What you listen to |
| Stream Mix | A separate output for the audience |
| Line Out | A selected physical or virtual output |
| Voice Chat | What you send to chat. The Chat input is excluded to prevent a return loop. |

Use **Follow physical faders and buttons** to follow changes from the desk. The first report establishes the starting positions. Local microphone and line-in processing applies to the running mix. It leaves the source available to other apps with their own settings.

Use **Stop mixer** before changing endpoints. If a route is rejected, check for a missing source, an output used as its own input or another active audio session. A saved preset does not start capture.

## Cooling, cameras and monitors

- **Fans.** Read the controller. Select the port and check its reported speed. Choose a mode and, for a custom curve, a supported temperature source. Review each port using **Review fan settings** or use **Review connected fans** for a group. For a temporary program, use **Stop fan session** and check that the previous settings return. Confirm restoration before relying on automatic control.
- **Cameras.** Read available settings before choosing a preset. If a manual control is disabled, check the corresponding automatic mode and the camera’s reported range. Framing and HDR choices vary by connection.
- **Displays.** Choose the intended panel, resolution and refresh rate. Check the new mode before selecting **Keep**. Choose **Revert** or allow the confirmation to expire if the mode is unusable. Check color profiles separately.

See [device compatibility](catalog-audit.md) for transport limits and the [macro guide](guide.md#editing-and-recording-macros) for triggers, play modes and uploads.
