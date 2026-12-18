import QtQuick
import Quickshell
import Quickshell.Io
import qs.Ui
import qs.Commons
import qs.Commons as Commons

// hyprgroup: the focused Hyprland virtual-desktop group, in the bar, with a compact switcher
// panel. Following the Hyprland CLI-core + shell-UI split, this widget has no logic of its own:
// it tails $XDG_RUNTIME_DIR/hyprgroup/state.json (written by the `hyprgroup watch` user service)
// and drives everything through the `hyprgroup` CLI. Richer management (capture, delete, edit)
// is the CLI's job — `hyprgroup capture <name>`, `hyprgroup delete <name>`, `hyprgroup edit`.
BarWidget {
  id: root
  moduleName: "hyprgroup"

  // Mirrors engine::EstateStatus (see hyprgroup `status --json`).
  property var state: ({ focused_groups: [], groups: [] })
  readonly property var groups: state.groups || []
  readonly property string focusedGroup:
    (state.focused_groups && state.focused_groups.length > 0) ? state.focused_groups[0] : ""
  readonly property int activeCount: groups.filter(function (g) { return g.active }).length
  readonly property string glyph: String.fromCharCode(0xf009) // nf-fa-th_large: a 2x2 grid

  property bool popupOpen: false

  function close() { popupOpen = false }
  // Single-quote a value for the bash -lc that bar.run uses, so a group name with spaces or
  // quotes stays one literal argument.
  function shq(s) { return "'" + String(s).split("'").join("'\\''") + "'" }
  function cli(args) { if (root.bar) root.bar.run("hyprgroup " + args) }

  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  FileView {
    path: Quickshell.env("XDG_RUNTIME_DIR") + "/hyprgroup/state.json"
    watchChanges: true
    onFileChanged: reload()
    onLoaded: { try { root.state = JSON.parse(text()) } catch (e) {} }
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: root.focusedGroup ? (root.glyph + "  " + root.focusedGroup) : root.glyph
    active: root.focusedGroup !== "" || root.activeCount > 0
    opacity: active ? 1 : 0.65
    tooltipText: root.tooltip()
    onPressed: function (mouseButton) {
      if (mouseButton === Qt.RightButton)
        root.cli("menu")           // right-click: the shell-agnostic dmenu picker
      else
        root.popupOpen = !root.popupOpen
    }
  }

  function tooltip() {
    if (root.groups.length === 0)
      return "hyprgroup: no groups yet.\nClick to manage."
    var lines = []
    for (var i = 0; i < root.groups.length; i++) {
      var g = root.groups[i]
      lines.push((g.active ? "● " : "○ ") + g.name
                 + "  " + g.windows_present + "/" + g.windows_expected)
    }
    var head = root.focusedGroup ? ("In group: " + root.focusedGroup) : "No group focused"
    return head + "\n" + lines.join("\n") + "\nClick to switch · right-click for the picker."
  }

  PopupCard {
    id: popup
    anchorItem: root
    bar: root.bar
    owner: root
    open: root.popupOpen
    contentWidth: popup.fittedContentWidth(Style.space(300))
    contentHeight: popup.fittedContentHeight(column.implicitHeight)

    Column {
      id: column
      width: parent.width
      spacing: Style.space(4)

      Text {
        textFormat: Text.PlainText
        text: "Groups"
        color: Commons.Color.popups.text
        font.family: Style.font.family
        font.pixelSize: Style.font.subtitle
        font.bold: true
      }

      Text {
        visible: root.groups.length === 0
        width: parent.width
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        text: "No groups yet. Capture the current desktop:\nhyprgroup capture <name>"
        color: Qt.darker(Commons.Color.popups.text, 1.3)
        font.family: Style.font.family
        font.pixelSize: Style.font.bodySmall
      }

      Repeater {
        model: root.groups

        // A group row, optionally preceded by a separator. `separator_before` (from the group's
        // config, mirrored into the published state) draws a divider above the row, so a config can
        // cluster groups into visual sections. The divider is skipped on the first row — nothing
        // precedes it — so setting it there is harmless.
        delegate: Column {
          id: rowItem
          required property var modelData
          required property int index
          width: column.width
          spacing: 0

          readonly property bool showSeparator:
            rowItem.index > 0 && rowItem.modelData.separator_before === true

          Item {
            width: parent.width
            height: rowItem.showSeparator ? Style.space(11) : 0
            visible: rowItem.showSeparator
            Rectangle {
              anchors.verticalCenter: parent.verticalCenter
              width: parent.width
              height: 1
              opacity: 0.3
              color: Qt.darker(Commons.Color.popups.text, 2.0)
            }
          }

          Rectangle {
          id: rowBg
          width: parent.width
          height: Style.space(26)
          radius: Style.spacing.labelGap
          color: rowArea.containsMouse
                 ? Style.normalFillFor(Commons.Color.popups.text, Commons.Color.accent)
                 : "transparent"

          MouseArea {
            id: rowArea
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: {
              root.cli("switch " + root.shq(rowItem.modelData.name))
              root.close()
            }
          }

          Row {
            anchors.fill: parent
            anchors.leftMargin: Style.space(10)
            anchors.rightMargin: Style.space(10)
            spacing: Style.space(8)

            // ● marks the group you are currently on (focused), so the switcher reads as "where am
            // I"; the count on the right still shows how many of each group's windows are up.
            Text {
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: rowItem.modelData.name === root.focusedGroup ? "●" : "○"
              color: rowItem.modelData.name === root.focusedGroup
                     ? Commons.Color.accent
                     : Qt.darker(Commons.Color.popups.text, 1.5)
              font.family: Style.font.family
              font.pixelSize: Style.font.body
            }

            Text {
              anchors.verticalCenter: parent.verticalCenter
              width: parent.width - Style.space(96)
              elide: Text.ElideRight
              textFormat: Text.PlainText
              text: rowItem.modelData.name
              color: Commons.Color.popups.text
              font.family: Style.font.family
              font.pixelSize: Style.font.body
            }

            Text {
              anchors.verticalCenter: parent.verticalCenter
              textFormat: Text.PlainText
              text: (rowItem.modelData.windows_present === undefined ? 0 : rowItem.modelData.windows_present)
                    + "/" + (rowItem.modelData.windows_expected === undefined ? 0 : rowItem.modelData.windows_expected)
              color: Qt.darker(Commons.Color.popups.text, 1.4)
              font.family: Style.font.family
              font.pixelSize: Style.font.caption
            }
          }
          }
        }
      }

      Rectangle {
        width: parent.width
        height: 1
        opacity: 0.3
        color: Qt.darker(Commons.Color.popups.text, 2.0)
        visible: root.groups.length > 0
      }

      Text {
        width: parent.width
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        text: "Click a group to switch to it — instantly, on every monitor. Right-click the bar icon for the picker. Bring groups up or down, capture, delete and edit with the CLI."
        color: Qt.darker(Commons.Color.popups.text, 1.4)
        font.family: Style.font.family
        font.pixelSize: Style.font.caption
      }
    }
  }
}
