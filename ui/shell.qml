// toroid — original Quickshell UI by Jon Graeter (GPL-3.0-or-later).
//
// A "radio bench": port/radio rail on the left, channel grid in the
// middle, selected-channel inspector underneath, safety status strip
// along the bottom. Not a CHIRP clone and not ferric's forge bench.
//
// Backend contract (src/main.rs `--radio <id> backend` mode, JSON lines):
//   ports | check-port <path> | fix-access
//   load <img> | save <img> <session.json>
//   download <port> <img>
//   upload-prepare <port> <img>     (backup + ident/firmware verify)
//   upload-execute <port> <img> --confirm
//   export-csv <img> <csv> | import-csv <img> <csv>
// Session bootstrap: /tmp/toroid-data-<user>.json
//   {engine,radio,image,home,ports:[{path,accessible}],selected_port}
// Radios: uv5r (Baofeng UV-5R, 128ch, 9600) and uvk5 (Xindalong /
// Quansheng UV-K5 family, 200ch numbered 1-200, 38400). The backend
// load result carries the driver's shape (counts, modes, powers,
// inspector extras); the constants below only seed the blank grid
// before any image is loaded.

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import Quickshell
import Quickshell.Io

ShellRoot {
    id: root

    // ---- palette: deep blue-charcoal, copper accent (Omarchy family) ----
    readonly property color ink: "#0e1016"
    readonly property color panel: "#151823"
    readonly property color card: "#1b1f2d"
    readonly property color cardHi: "#232839"
    readonly property color hairline: "#2b3049"
    readonly property color copper: "#e07840"
    readonly property color copperHi: "#f08a4b"
    readonly property color copperDim: "#7c4526"
    readonly property color textMain: "#ece9e2"
    readonly property color textMuted: "#a09dab"
    readonly property color textFaint: "#6e6a7d"
    readonly property color good: "#7fb069"
    readonly property color danger: "#e05a4e"

    readonly property string sans: "Adwaita Sans"
    readonly property string mono: "JetBrainsMono Nerd Font"

    readonly property string userName: Quickshell.env("USER") || "user"
    readonly property string engineBin: Quickshell.env("TOROID_ENGINE_BIN") || "toroid"
    readonly property string dataPath: "/tmp/toroid-data-" + userName + ".json"
    readonly property string sessionPath: "/tmp/toroid-session-" + userName + ".json"

    property string homeDir: ""
    property string radio: "uv5r"
    property string radioName: "Baofeng UV-5R"
    property int channelCount: 128
    property int firstChannel: 0
    property int baud: 9600
    property int maxNameLen: 7
    property var modes: ["FM", "NFM"]
    property var powers: ["High", "Low"]
    property bool hasSkip: true
    property string variant: ""
    property string imagePath: ""
    property string firmware: ""
    property string ident: ""
    property var problems: []
    property var ports: []            // [{path, accessible}]
    property string selectedPort: ""
    property string inaccessiblePort: ""   // first port we cannot open
    property bool manualInaccessible: false // typed/preselected port denied
    property bool loaded: false
    property bool dirty: false
    property bool busy: false
    property int selected: 0
    property int rev: 0          // bumped on any channel edit; inspector binds to it
    property string status: "Open an image, or download one from the radio."
    property real progress: -1   // 0..1, -1 hidden

    // confirm dialog state
    property string confirmTitle: ""
    property string confirmBody: ""
    property string confirmLabel: "Confirm"
    property string confirmAction: ""
    property string pendingBackup: ""
    property string pendingRadio: ""

    ListModel { id: channels }

    FileView {
        id: dataFile
        path: root.dataPath
        blockLoading: true
        printErrors: false
    }

    Component.onCompleted: {
        let image = "";
        let preselected = "";
        try {
            const data = JSON.parse(dataFile.text());
            homeDir = data.home || "";
            ports = data.ports || [];
            image = data.image || "";
            preselected = data.selected_port || "";
            if (data.radio)
                applyRadioDefaults(data.radio);
        } catch (e) {}
        if (preselected)
            selectedPort = preselected;
        else if (ports.length > 0)
            selectedPort = ports[0].path;
        recomputeAccess();
        imageField.text = image || (homeDir + "/" + radio + ".img");
        csvField.text = homeDir + "/" + radio + ".csv";
        blankGrid();
        refreshPorts(() => { if (image) loadImage(image); });
    }

    // Blank-grid shape per radio, before an image is loaded. Once
    // loaded, the backend's load result is authoritative.
    function applyRadioDefaults(id) {
        radio = id;
        if (id === "uvk5") {
            radioName = "Xindalong UV-K5 / Quansheng UV-K5";
            channelCount = 200; firstChannel = 1; baud = 38400;
            maxNameLen = 10; modes = ["FM", "NFM", "AM", "NAM", "USB"];
            powers = ["High", "Med", "Low"]; hasSkip = false;
        } else {
            radioName = "Baofeng UV-5R";
            channelCount = 128; firstChannel = 0; baud = 9600;
            maxNameLen = 7; modes = ["FM", "NFM"];
            powers = ["High", "Low"]; hasSkip = true;
        }
        variant = "";
    }

    function switchRadio(id) {
        if (id === radio || busy)
            return;
        if (dirty) {
            pendingRadio = id;
            askConfirm("Discard unsaved edits?",
                "Switching radios throws away the grid's unsaved changes.",
                "Discard and switch", "switch-radio");
            return;
        }
        doSwitchRadio(id);
    }

    function doSwitchRadio(id) {
        const oldDefault = homeDir + "/" + radio + ".img";
        const oldCsv = homeDir + "/" + radio + ".csv";
        applyRadioDefaults(id);
        loaded = false;
        dirty = false;
        firmware = "";
        ident = "";
        problems = [];
        selected = 0;
        if (imageField.text === oldDefault)
            imageField.text = homeDir + "/" + radio + ".img";
        if (csvField.text === oldCsv)
            csvField.text = homeDir + "/" + radio + ".csv";
        blankGrid();
        setStatus(radioName + " selected (" + channelCount + " channels, " +
                  baud + " baud). Open an image, or download one from the radio.");
    }

    function blankGrid() {
        channels.clear();
        for (let i = 0; i < channelCount; i++)
            channels.append(emptyChannel(firstChannel + i));
    }

    function emptyChannel(n) {
        return {
            number: n, empty: true, freq: "", name: "", duplex: "",
            offset: "0.000000", tmode: "", rtone: "88.5", ctone: "88.5",
            dtcs: 23, rx_dtcs: 23, polarity: "NN", cross: "Tone->Tone",
            power: "High", mode: "FM", skip: false, bcl: false,
            pttid: 0, scode: 1, scanlists: 0, tx_lock: false, frev: false,
            dtmf_decode: false, scrambler: 0,
            step: root.radio === "uvk5" ? "12.50" : "5.00"
        };
    }

    function setStatus(msg) { status = msg; }

    function markDirty() {
        dirty = true;
        rev++;
    }

    function channelAt(i) {
        // rev dependency so inspector bindings refresh after edits
        const _r = rev;
        if (i < 0 || i >= channels.count)
            return emptyChannel(0);
        return channels.get(i);
    }

    function setField(i, field, value) {
        channels.setProperty(i, field, value);
        if (field === "freq")
            channels.setProperty(i, "empty", value.trim() === "");
        markDirty();
    }

    function cycle(i, field, values) {
        const cur = channels.get(i)[field];
        const next = values[(values.indexOf(cur) + 1) % values.length];
        setField(i, field, next);
    }

    // ---- backend plumbing ----
    Component {
        id: backendRunner
        Process {
            property var done: null
            property string lastLine: ""
            stdout: SplitParser {
                onRead: (line) => {
                    if (!line || line.trim() === "")
                        return;
                    try {
                        const msg = JSON.parse(line);
                        if (msg.event === "progress") {
                            root.progress = msg.total > 0 ? msg.done / msg.total : -1;
                            root.setStatus(msg.msg + " — " +
                                Math.round(root.progress * 100) + "%");
                            return;
                        }
                    } catch (e) {}
                    lastLine = line;
                }
            }
            onExited: (code) => {
                root.busy = false;
                root.progress = -1;
                let result = null;
                try { result = JSON.parse(lastLine); } catch (e) {}
                if (done)
                    done(code, result);
                destroy();
            }
        }
    }

    function runBackend(args, done) {
        if (busy)
            return;
        busy = true;
        const proc = backendRunner.createObject(root, {
            command: [engineBin, "--radio", radio, "backend"].concat(args),
            done: done || null
        });
        proc.running = true;
    }

    function backendError(result, fallback) {
        const msg = (result && result.error) ? result.error : fallback;
        setStatus("⚠ " + msg);
        // A permission failure should surface the one-click fix
        // banner, not just sit in the status strip.
        if (msg.indexOf("permission denied") >= 0)
            refreshPorts();
    }

    function portPaths() {
        return ports.map(p => p.path);
    }

    function recomputeAccess() {
        inaccessiblePort = "";
        for (let i = 0; i < ports.length; i++) {
            if (!ports[i].accessible) {
                inaccessiblePort = ports[i].path;
                break;
            }
        }
        if (!inaccessiblePort && manualInaccessible && selectedPort)
            inaccessiblePort = selectedPort;
    }

    // A typed-in or preselected port (not in the enumerated list)
    // still gets its accessibility checked for the banner.
    function checkSelectedPort(done) {
        if (!selectedPort || portPaths().indexOf(selectedPort) >= 0) {
            manualInaccessible = false;
            recomputeAccess();
            if (done) done();
            return;
        }
        runBackend(["check-port", selectedPort], (code, result) => {
            manualInaccessible = !!(result && result.ok &&
                                    result.exists && !result.accessible);
            recomputeAccess();
            if (done) done();
        });
    }

    function refreshPorts(done) {
        runBackend(["ports"], (code, result) => {
            if (result && result.ok) {
                ports = result.ports || [];
                if (!selectedPort && ports.length > 0)
                    selectedPort = ports[0].path;
                if (ports.length === 0 && !loaded && !selectedPort)
                    setStatus("No serial cable detected. Plug in the " + radioName + " cable, then Refresh. You can still open and edit an image file.");
            }
            checkSelectedPort(done);
        });
    }

    // One-time cable-access fix: backend runs pkexec with a fixed
    // command (install udev rule + reload + trigger); the password
    // prompt is the system's. Then port state refreshes.
    function fixAccess() {
        setStatus("Fixing cable access — approve the system password prompt…");
        runBackend(["fix-access"], (code, result) => {
            if (result && result.ok) {
                ports = result.ports || [];
                manualInaccessible = false;
                setStatus(result.message || "Cable access fixed.");
                checkSelectedPort();
            } else {
                const msg = (result && result.error)
                    ? result.error
                    : "the access fix did not complete";
                setStatus("⚠ Cable access fix did not complete.");
                askConfirm("Fix didn't complete", msg, "OK", "noop");
                refreshPorts();
            }
        });
    }

    function applyLoaded(result) {
        imagePath = result.path;
        imageField.text = result.path;
        if (result.radio)
            radio = result.radio;
        radioName = result.radio_name || radioName;
        channelCount = result.channel_count || channelCount;
        firstChannel = result.first_channel || 0;
        baud = result.baud || baud;
        maxNameLen = result.max_name_len || maxNameLen;
        modes = result.modes || modes;
        powers = result.powers || powers;
        hasSkip = result.has_skip !== undefined ? result.has_skip : hasSkip;
        variant = result.variant || "";
        firmware = result.firmware || "";
        ident = result.ident || "";
        problems = result.problems || [];
        channels.clear();
        for (let i = 0; i < result.channels.length; i++)
            channels.append(result.channels[i]);
        loaded = true;
        dirty = false;
        rev++;
        const firstNamed = result.channels.findIndex(c => !c.empty && c.name !== "");
        if (firstNamed >= 0) {
            selected = firstNamed;
            Qt.callLater(() => grid.positionViewAtIndex(firstNamed, ListView.Center));
        }
        const live = result.channels.filter(c => !c.empty).length;
        let msg = "Loaded " + result.path + " — " + live + " channels, firmware " +
                  (firmware || "?") +
                  (variant ? " (" + variant + ")" : "") + ".";
        if (problems.length > 0)
            msg += "  ⚠ " + problems.join("  ⚠ ");
        setStatus(msg);
    }

    function loadImage(path) {
        setStatus("Loading " + path + " …");
        runBackend(["load", path], (code, result) => {
            if (result && result.ok)
                applyLoaded(result);
            else
                backendError(result, "could not load " + path);
        });
    }

    function sessionJson() {
        const rows = [];
        for (let i = 0; i < channels.count; i++) {
            const c = channels.get(i);
            rows.push({
                number: c.number, empty: c.empty, freq: c.freq, name: c.name,
                duplex: c.duplex, offset: c.offset, tmode: c.tmode,
                rtone: c.rtone, ctone: c.ctone, dtcs: c.dtcs,
                rx_dtcs: c.rx_dtcs, polarity: c.polarity, cross: c.cross,
                power: c.power, mode: c.mode, skip: c.skip, bcl: c.bcl,
                pttid: c.pttid, scode: c.scode, scanlists: c.scanlists, tx_lock: c.tx_lock,
                frev: c.frev, dtmf_decode: c.dtmf_decode,
                scrambler: c.scrambler, step: c.step
            });
        }
        return JSON.stringify({ channels: rows });
    }

    Component {
        id: sessionWriter
        Process {
            property var done: null
            onExited: (code) => { if (done) done(code); destroy(); }
        }
    }

    function saveImage(done) {
        if (!loaded) {
            setStatus("Nothing to save — open or download an image first.");
            return;
        }
        const proc = sessionWriter.createObject(root, {
            command: ["bash", "-c", "printf %s \"$1\" > \"$2\"", "bash",
                      sessionJson(), sessionPath],
            done: (code) => {
                runBackend(["save", imagePath, sessionPath], (code2, result) => {
                    if (result && result.ok) {
                        applyLoaded(result);
                        setStatus("Saved " + imagePath + " (" + result.changed +
                                  " channel(s) changed; untouched bytes preserved).");
                        if (done) done(true);
                    } else {
                        backendError(result, "save failed");
                        if (done) done(false);
                    }
                });
            }
        });
        proc.running = true;
    }

    function askConfirm(title, body, label, action) {
        confirmTitle = title;
        confirmBody = body;
        confirmLabel = label;
        confirmAction = action;
    }

    function doConfirm() {
        const action = confirmAction;
        confirmAction = "";
        if (action === "download") {
            const path = imageField.text.trim();
            setStatus("Downloading from radio on " + selectedPort + " …");
            runBackend(["download", selectedPort, path], (code, result) => {
                if (result && result.ok) {
                    applyLoaded(result);
                    setStatus("Downloaded from radio to " + path +
                              ". This file is your master copy — edits save here, upload sends it back.");
                } else {
                    backendError(result, "download failed");
                }
            });
        } else if (action === "upload-prepare") {
            setStatus("Backing up the radio's current image and verifying identity + firmware …");
            runBackend(["upload-prepare", selectedPort, imagePath], (code, result) => {
                if (result && result.ok) {
                    pendingBackup = result.backup;
                    askConfirm(
                        "Backup taken — ready to write",
                        "Backup saved to:\n" + result.backup +
                        "\n\nIdentity and firmware (" + result.firmware +
                        ") match this image. Nothing has been written yet.\n\n" +
                        (root.radio === "uvk5" ? "Power-cycle the radio now (off, then on, volume up, quiet channel), then upload. The radio resets itself when the upload finishes." : "Power-cycle the radio now (off, then on, volume up, quiet channel), then upload."),
                        "Upload to radio", "upload-execute");
                } else {
                    backendError(result, "backup/verify failed — nothing was written");
                }
            });
        } else if (action === "upload-execute") {
            setStatus("Uploading to radio on " + selectedPort + " … do not unplug the cable.");
            runBackend(["upload-execute", selectedPort, imagePath, "--confirm"],
                (code, result) => {
                    if (result && result.ok) {
                        setStatus("Upload complete. Power-cycle the radio to use the new channels. " +
                                  "Undo file: " + pendingBackup);
                    } else {
                        backendError(result, "upload failed");
                    }
                });
        } else if (action === "switch-radio") {
            doSwitchRadio(pendingRadio);
        } else if (action === "noop") {
            // Informational dialog (e.g. manual fix commands).
        } else if (action === "open-discard") {
            loadImage(imageField.text.trim());
        } else if (action === "import-csv") {
            runBackend(["import-csv", imagePath, csvField.text.trim()],
                (code, result) => {
                    if (result && result.ok) {
                        applyLoaded(result);
                        setStatus("Imported " + result.imported + " channel(s) from CSV into " +
                                  imagePath + ". Review, then upload when ready.");
                    } else {
                        backendError(result, "CSV import failed");
                    }
                });
        }
    }

    // ---- reusable bits ----
    component RailButton: Rectangle {
        property string label: ""
        property bool primary: false
        property bool dangerBtn: false
        property bool enabledBtn: true
        signal clicked()
        height: 36
        radius: 8
        color: primary ? copper : (dangerBtn ? "transparent" : card)
        border.color: dangerBtn ? danger : (primary ? copper : hairline)
        border.width: 1
        opacity: enabledBtn && !root.busy ? 1.0 : 0.45
        Text {
            anchors.centerIn: parent
            text: label
            color: primary ? "#17130f" : (dangerBtn ? danger : textMain)
            font.family: sans
            font.pixelSize: 13
            font.bold: primary
        }
        MouseArea {
            anchors.fill: parent
            enabled: enabledBtn && !root.busy
            cursorShape: Qt.PointingHandCursor
            onClicked: parent.clicked()
        }
    }

    component Field: Rectangle {
        property alias text: input.text
        property string placeholder: ""
        property bool monoFont: true
        signal edited(string value)
        height: 34
        radius: 7
        color: ink
        border.color: input.activeFocus ? copper : hairline
        border.width: 1
        TextInput {
            id: input
            anchors.fill: parent
            anchors.leftMargin: 9
            anchors.rightMargin: 9
            verticalAlignment: TextInput.AlignVCenter
            color: textMain
            font.family: monoFont ? mono : sans
            font.pixelSize: 13
            clip: true
            onEditingFinished: parent.edited(text)
        }
        Text {
            anchors.left: parent.left
            anchors.leftMargin: 9
            anchors.verticalCenter: parent.verticalCenter
            text: placeholder
            color: textFaint
            font.family: monoFont ? mono : sans
            font.pixelSize: 13
            visible: input.text === ""
        }
    }

    component SectionLabel: Text {
        color: textFaint
        font.family: sans
        font.pixelSize: 11
        font.bold: true
        font.letterSpacing: 1.6
    }

    FloatingWindow {
        id: window
        title: "toroid — radio bench"
        implicitWidth: 1280
        implicitHeight: 840
        color: panel

        RowLayout {
            anchors.fill: parent
            spacing: 0

            // ---------- left rail ----------
            Rectangle {
                Layout.preferredWidth: 304
                Layout.fillHeight: true
                color: ink

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 20
                    // Tighten up while the access banner is showing
                    // so the CSV controls stay on screen.
                    spacing: root.inaccessiblePort !== "" ? 8 : 13

                    RowLayout {
                        spacing: 14
                        Canvas {
                            id: ring
                            width: 58; height: 58
                            onPaint: {
                                const ctx = getContext("2d");
                                ctx.clearRect(0, 0, width, height);
                                const cx = width / 2, cy = height / 2;
                                // toroid core
                                ctx.strokeStyle = "#e07840";
                                ctx.lineWidth = 3;
                                ctx.beginPath();
                                ctx.arc(cx, cy, 24, 0, Math.PI * 2);
                                ctx.stroke();
                                ctx.strokeStyle = "#7c4526";
                                ctx.lineWidth = 2;
                                ctx.beginPath();
                                ctx.arc(cx, cy, 12, 0, Math.PI * 2);
                                ctx.stroke();
                                // windings
                                ctx.strokeStyle = "#f08a4b";
                                ctx.lineWidth = 2.4;
                                for (let i = 0; i < 18; i++) {
                                    const a = i / 18 * Math.PI * 2;
                                    ctx.beginPath();
                                    ctx.moveTo(cx + Math.cos(a) * 11, cy + Math.sin(a) * 11);
                                    ctx.lineTo(cx + Math.cos(a) * 25, cy + Math.sin(a) * 25);
                                    ctx.stroke();
                                }
                                ctx.fillStyle = "#ece9e2";
                                ctx.beginPath();
                                ctx.arc(cx, cy, 2.6, 0, Math.PI * 2);
                                ctx.fill();
                            }
                        }
                        ColumnLayout {
                            spacing: 1
                            Text {
                                text: "toroid"
                                color: textMain
                                font.family: sans
                                font.pixelSize: 27
                                font.bold: true
                            }
                            Text {
                                text: "radio bench · v0.2.1-dev"
                                color: textMuted
                                font.family: mono
                                font.pixelSize: 11
                            }
                        }
                    }

                    SectionLabel { text: "RADIO" }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        Repeater {
                            model: [["uv5r", "UV-5R"], ["uvk5", "UV-K5"]]
                            Rectangle {
                                Layout.fillWidth: true
                                height: 36
                                radius: 8
                                color: modelData[0] === root.radio ? copperDim : card
                                border.color: modelData[0] === root.radio ? copper : hairline
                                border.width: 1
                                Text {
                                    anchors.centerIn: parent
                                    text: modelData[1]
                                    color: textMain
                                    font.family: sans
                                    font.pixelSize: 14
                                    font.bold: modelData[0] === root.radio
                                }
                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: root.switchRadio(modelData[0])
                                }
                            }
                        }
                    }
                    Text {
                        Layout.fillWidth: true
                        text: root.radioName + " · " + root.channelCount +
                              " ch · " + root.baud + " 8N1" +
                              (root.variant ? " · " + root.variant : "")
                        wrapMode: Text.WordWrap
                        color: textFaint
                        font.family: mono
                        font.pixelSize: 11
                        lineHeight: 1.25
                    }

                    SectionLabel { text: "SERIAL PORT" }
                    Field {
                        id: portField
                        Layout.fillWidth: true
                        placeholder: "/dev/ttyUSB0"
                        text: root.selectedPort
                        onEdited: (v) => {
                            root.selectedPort = v.trim();
                            root.checkSelectedPort();
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        Repeater {
                            model: root.ports
                            Rectangle {
                                height: 24
                                width: portLabel.implicitWidth + 18
                                radius: 12
                                color: modelData.path === root.selectedPort ? copperDim : card
                                border.color: modelData.accessible ? hairline : danger
                                border.width: 1
                                Text {
                                    id: portLabel
                                    anchors.centerIn: parent
                                    text: modelData.path.replace("/dev/", "") +
                                          (modelData.accessible ? "" : "  ⚠")
                                    color: modelData.accessible ? textMain : danger
                                    font.family: mono
                                    font.pixelSize: 11
                                }
                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        root.selectedPort = modelData.path;
                                        portField.text = modelData.path;
                                        root.checkSelectedPort();
                                    }
                                }
                            }
                        }
                        Item { Layout.fillWidth: true }
                        Text {
                            text: "Refresh"
                            color: copperHi
                            font.family: sans
                            font.pixelSize: 12
                            MouseArea {
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: root.refreshPorts()
                            }
                        }
                    }
                    Text {
                        Layout.fillWidth: true
                        visible: root.ports.length === 0 && root.inaccessiblePort === ""
                        text: "No cable detected yet. Cable access is handled automatically — if a plugged-in cable ever has a permission problem, toroid will offer a one-click fix here."
                        wrapMode: Text.WordWrap
                        color: textFaint
                        font.family: sans
                        font.pixelSize: 12
                        lineHeight: 1.25
                    }

                    // One-time cable-access fix banner: only when a
                    // detected (or typed-in) port cannot be opened.
                    Rectangle {
                        Layout.fillWidth: true
                        visible: root.inaccessiblePort !== ""
                        implicitHeight: fixCol.implicitHeight + 22
                        radius: 9
                        color: "#2a1d1a"
                        border.color: danger
                        border.width: 1
                        ColumnLayout {
                            id: fixCol
                            anchors.fill: parent
                            anchors.margins: 11
                            spacing: 8
                            Text {
                                Layout.fillWidth: true
                                text: "Cable found, but no permission"
                                color: textMain
                                font.family: sans
                                font.pixelSize: 13
                                font.bold: true
                            }
                            Text {
                                Layout.fillWidth: true
                                wrapMode: Text.WordWrap
                                text: root.inaccessiblePort +
                                      " can't be opened by your session yet. One-time fix: toroid installs a udev rule so USB serial cables just work — one password prompt, no group, no re-login."
                                color: textMuted
                                font.family: sans
                                font.pixelSize: 12
                                lineHeight: 1.25
                            }
                            RailButton {
                                Layout.fillWidth: true
                                label: "Fix cable access"
                                primary: true
                                onClicked: root.fixAccess()
                            }
                        }
                    }

                    SectionLabel { text: "IMAGE FILE" }
                    Field {
                        id: imageField
                        Layout.fillWidth: true
                        placeholder: "~/radio.img"
                    }
                    RailButton {
                        Layout.fillWidth: true
                        label: "Open image"
                        onClicked: {
                            const path = imageField.text.trim();
                            if (root.dirty)
                                root.askConfirm("Discard unsaved edits?",
                                    "The grid has unsaved changes. Opening another image throws them away.",
                                    "Discard and open", "open-discard");
                            else
                                root.loadImage(path);
                        }
                    }
                    RailButton {
                        Layout.fillWidth: true
                        label: "⇩  Download from radio"
                        enabledBtn: root.selectedPort !== ""
                        onClicked: root.askConfirm(
                            "Download from radio?",
                            (root.radio === "uvk5"
                                ? "UV-K5 family: radio ON first, then cable firmly in mic/spkr jack, volume up, quiet channel. (It may not work if you turn the radio on with the cable already attached.)\n\n"
                                : "Radio off → cable firmly in mic/spkr jack → radio on, volume up, quiet channel.\n\n") +
                            "This writes the radio's memory to:\n" + imageField.text.trim() +
                            "\n(replacing that file if it exists). The radio itself is only read.",
                            "Download", "download")
                    }
                    RailButton {
                        Layout.fillWidth: true
                        label: root.dirty ? "Save image  ●" : "Save image"
                        primary: true
                        enabledBtn: root.loaded
                        onClicked: root.saveImage(null)
                    }
                    RailButton {
                        Layout.fillWidth: true
                        label: "⇧  Upload to radio"
                        dangerBtn: true
                        enabledBtn: root.loaded && root.selectedPort !== "" && !root.dirty
                        onClicked: root.askConfirm(
                            "Upload to radio?",
                            "toroid will first download the radio's current image to a timestamped backup " +
                            "and verify the radio's identity + firmware match this image. If anything mismatches, it aborts " +
                            "and writes nothing.\n\nSave first if the grid changed — upload sends the file on disk.",
                            "Back up and verify", "upload-prepare")
                    }
                    Text {
                        Layout.fillWidth: true
                        visible: root.dirty
                        text: "Unsaved edits — Save before upload."
                        color: copperHi
                        font.family: sans
                        font.pixelSize: 12
                    }

                    SectionLabel { text: "CHIRP CSV" }
                    Field {
                        id: csvField
                        Layout.fillWidth: true
                        placeholder: "~/radio.csv"
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        RailButton {
                            Layout.fillWidth: true
                            label: "Export"
                            enabledBtn: root.loaded
                            onClicked: {
                                const doExport = () => root.runBackend(
                                    ["export-csv", root.imagePath, csvField.text.trim()],
                                    (code, result) => {
                                        if (result && result.ok)
                                            root.setStatus("Exported CHIRP CSV to " + csvField.text.trim());
                                        else
                                            root.backendError(result, "CSV export failed");
                                    });
                                if (root.dirty)
                                    root.saveImage((ok) => { if (ok) doExport(); });
                                else
                                    doExport();
                            }
                        }
                        RailButton {
                            Layout.fillWidth: true
                            label: "Import"
                            enabledBtn: root.loaded
                            onClicked: root.askConfirm(
                                "Import CSV into image?",
                                "Rows in " + csvField.text.trim() +
                                " replace channels at the same locations in " + root.imagePath +
                                ". Other channels stay. Nothing goes to the radio until you upload.",
                                "Import", "import-csv")
                        }
                    }

                    Item { Layout.fillHeight: true }

                    Rectangle {
                        Layout.fillWidth: true
                        // Yield the space to the access-fix banner
                        // when it is showing; rail height is finite.
                        visible: root.inaccessiblePort === ""
                        implicitHeight: safetyText.implicitHeight + 22
                        radius: 9
                        color: card
                        border.color: hairline
                        border.width: 1
                        Text {
                            id: safetyText
                            anchors.fill: parent
                            anchors.margins: 11
                            wrapMode: Text.WordWrap
                            text: "Safety: every upload is preceded by a fresh backup download + ident/firmware verification. Settings and calibration bytes toroid doesn't model are preserved untouched."
                            color: textMuted
                            font.family: sans
                            font.pixelSize: 12
                            lineHeight: 1.25
                        }
                    }
                }
            }

            // ---------- main bench ----------
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0

                // header
                RowLayout {
                    Layout.fillWidth: true
                    Layout.leftMargin: 18
                    Layout.rightMargin: 18
                    Layout.topMargin: 14
                    Layout.bottomMargin: 10
                    spacing: 12
                    ColumnLayout {
                        spacing: 1
                        Text {
                            text: root.loaded
                                ? root.imagePath.split("/").pop()
                                : "No image loaded"
                            color: textMain
                            font.family: sans
                            font.pixelSize: 19
                            font.bold: true
                        }
                        Text {
                            text: root.loaded
                                ? root.channelCount + " channels · click a cell to edit · clear the frequency to empty a channel"
                                : "Open an .img or download from the radio to start editing."
                            color: textMuted
                            font.family: sans
                            font.pixelSize: 12
                        }
                    }
                    Item { Layout.fillWidth: true }
                    Rectangle {
                        visible: root.loaded
                        height: 28
                        width: fwLabel.implicitWidth + 22
                        radius: 14
                        color: card
                        border.color: hairline
                        border.width: 1
                        Text {
                            id: fwLabel
                            anchors.centerIn: parent
                            text: "firmware " + (root.firmware || "?")
                            color: copperHi
                            font.family: mono
                            font.pixelSize: 12
                        }
                    }
                    Rectangle {
                        visible: root.dirty
                        height: 28
                        width: dirtyLabel.implicitWidth + 22
                        radius: 14
                        color: copperDim
                        Text {
                            id: dirtyLabel
                            anchors.centerIn: parent
                            text: "● unsaved"
                            color: textMain
                            font.family: sans
                            font.pixelSize: 12
                            font.bold: true
                        }
                    }
                }

                // grid header
                Rectangle {
                    Layout.fillWidth: true
                    Layout.leftMargin: 18
                    Layout.rightMargin: 18
                    height: 30
                    radius: 7
                    color: cardHi
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 10
                        anchors.rightMargin: 10
                        spacing: 6
                        Repeater {
                            model: [
                                ["#", 34], ["NAME", 88], ["FREQUENCY MHz", 122],
                                ["DUP", 52], ["OFFSET MHz", 104], ["TONE", 64],
                                ["TONE VALUE", 96], ["POWER", 62], ["MODE", 52],
                                [root.hasSkip ? "SKIP" : "SCAN", 44]
                            ]
                            Text {
                                Layout.preferredWidth: modelData[1]
                                text: modelData[0]
                                color: textFaint
                                font.family: sans
                                font.pixelSize: 11
                                font.bold: true
                                font.letterSpacing: 1.1
                            }
                        }
                        Item { Layout.fillWidth: true }
                    }
                }

                ListView {
                    id: grid
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.leftMargin: 18
                    Layout.rightMargin: 18
                    Layout.topMargin: 4
                    clip: true
                    model: channels
                    currentIndex: root.selected
                    boundsBehavior: Flickable.StopAtBounds
                    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

                    delegate: Rectangle {
                        id: row
                        width: grid.width
                        height: 34
                        radius: 6
                        color: index === root.selected
                            ? "#262b40"
                            : (index % 2 === 0 ? "transparent" : "#181c29")
                        border.color: index === root.selected ? copperDim : "transparent"
                        border.width: 1
                        opacity: empty ? 0.55 : 1.0

                        function toneValue() {
                            if (tmode === "Tone") return rtone;
                            if (tmode === "TSQL") return ctone;
                            if (tmode === "DTCS") return String(dtcs).padStart(3, "0");
                            if (tmode === "Cross") return cross;
                            return "";
                        }
                        function setToneValue(v) {
                            if (tmode === "Tone") root.setField(index, "rtone", v);
                            else if (tmode === "TSQL") {
                                root.setField(index, "ctone", v);
                                root.setField(index, "rtone", v);
                            } else if (tmode === "DTCS") {
                                const code = parseInt(v, 10);
                                if (!isNaN(code)) {
                                    root.setField(index, "dtcs", code);
                                    root.setField(index, "rx_dtcs", code);
                                }
                            } else if (tmode === "Cross") {
                                root.setField(index, "cross", v);
                            }
                        }

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 10
                            anchors.rightMargin: 10
                            spacing: 6

                            Text {
                                Layout.preferredWidth: 34
                                text: number
                                color: empty ? textFaint : copperHi
                                font.family: mono
                                font.pixelSize: 13
                                font.bold: true
                                MouseArea {
                                    anchors.fill: parent
                                    onClicked: root.selected = index
                                }
                            }
                            CellInput {
                                Layout.preferredWidth: 88
                                text: name
                                maxLen: root.maxNameLen
                                upper: root.radio === "uv5r"
                                onEdited: (v) => root.setField(index, "name",
                                    root.radio === "uv5r" ? v.toUpperCase() : v)
                                onFocused: root.selected = index
                            }
                            CellInput {
                                Layout.preferredWidth: 122
                                text: freq
                                placeholder: "— empty —"
                                onEdited: (v) => root.setField(index, "freq", v)
                                onFocused: root.selected = index
                            }
                            CycleCell {
                                Layout.preferredWidth: 52
                                text: duplex === "" ? "simp" : duplex
                                onClicked: {
                                    root.selected = index;
                                    root.cycle(index, "duplex",
                                        root.radio === "uvk5"
                                            ? ["", "-", "+", "off"]
                                            : ["", "-", "+", "split", "off"]);
                                }
                            }
                            CellInput {
                                Layout.preferredWidth: 104
                                text: offset
                                onEdited: (v) => root.setField(index, "offset", v)
                                onFocused: root.selected = index
                            }
                            CycleCell {
                                Layout.preferredWidth: 64
                                text: tmode === "" ? "none" : tmode
                                onClicked: {
                                    root.selected = index;
                                    root.cycle(index, "tmode",
                                        ["", "Tone", "TSQL", "DTCS", "Cross"]);
                                }
                            }
                            CellInput {
                                Layout.preferredWidth: 96
                                text: row.toneValue()
                                placeholder: tmode === "" ? "—" : ""
                                onEdited: (v) => row.setToneValue(v)
                                onFocused: root.selected = index
                            }
                            CycleCell {
                                Layout.preferredWidth: 62
                                text: power
                                onClicked: {
                                    root.selected = index;
                                    root.cycle(index, "power", root.powers);
                                }
                            }
                            CycleCell {
                                Layout.preferredWidth: 52
                                text: mode
                                onClicked: {
                                    root.selected = index;
                                    root.cycle(index, "mode", root.modes);
                                }
                            }
                            CycleCell {
                                Layout.preferredWidth: 44
                                text: root.hasSkip
                                    ? (skip ? "S" : "·")
                                    : ["·", "1", "2", "1+2", "3", "1+3", "2+3", "1+2+3"][scanlists]
                                onClicked: {
                                    root.selected = index;
                                    if (root.hasSkip)
                                        root.setField(index, "skip", !skip);
                                    else
                                        root.setField(index, "scanlists",
                                            (scanlists + 1) %
                                            (root.variant.indexOf("F4HWN") >= 0 ? 8 : 4));
                                }
                            }
                            Item { Layout.fillWidth: true }
                        }
                    }
                }

                // inspector
                Rectangle {
                    Layout.fillWidth: true
                    Layout.leftMargin: 18
                    Layout.rightMargin: 18
                    Layout.topMargin: 8
                    implicitHeight: 118
                    radius: 10
                    color: card
                    border.color: hairline
                    border.width: 1

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 13
                        spacing: 9

                        RowLayout {
                            spacing: 12
                            Text {
                                text: {
                                    const c = root.channelAt(root.selected);
                                    return "CH " + c.number +
                                        (c.empty ? "  ·  empty"
                                                 : "  ·  " + c.freq + " MHz" +
                                                   (c.name ? "  ·  " + c.name : ""));
                                }
                                color: textMain
                                font.family: mono
                                font.pixelSize: 14
                                font.bold: true
                            }
                            Item { Layout.fillWidth: true }
                            Text {
                                text: "Clear channel"
                                color: danger
                                font.family: sans
                                font.pixelSize: 12
                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        root.setField(root.selected, "freq", "");
                                        root.setField(root.selected, "name", "");
                                    }
                                }
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 9

                            InspectorField {
                                label: "rTONE TX"
                                value: root.channelAt(root.selected).rtone
                                onEdited: (v) => root.setField(root.selected, "rtone", v)
                            }
                            InspectorField {
                                label: "cTONE RX"
                                value: root.channelAt(root.selected).ctone
                                onEdited: (v) => root.setField(root.selected, "ctone", v)
                            }
                            InspectorField {
                                label: "DTCS TX"
                                value: String(root.channelAt(root.selected).dtcs).padStart(3, "0")
                                onEdited: (v) => {
                                    const code = parseInt(v, 10);
                                    if (!isNaN(code))
                                        root.setField(root.selected, "dtcs", code);
                                }
                            }
                            InspectorField {
                                label: "DTCS RX"
                                value: String(root.channelAt(root.selected).rx_dtcs).padStart(3, "0")
                                onEdited: (v) => {
                                    const code = parseInt(v, 10);
                                    if (!isNaN(code))
                                        root.setField(root.selected, "rx_dtcs", code);
                                }
                            }
                            InspectorCycle {
                                label: "POLARITY"
                                value: root.channelAt(root.selected).polarity
                                onClicked: root.cycle(root.selected, "polarity",
                                    ["NN", "NR", "RN", "RR"])
                            }
                            InspectorCycle {
                                label: "CROSS MODE"
                                value: root.channelAt(root.selected).cross
                                onClicked: root.cycle(root.selected, "cross",
                                    ["Tone->Tone", "Tone->DTCS", "DTCS->Tone",
                                     "->Tone", "->DTCS", "DTCS->", "DTCS->DTCS"])
                            }
                            InspectorCycle {
                                label: root.radio === "uvk5" ? "BCLO" : "BCL"
                                value: root.channelAt(root.selected).bcl ? "on" : "off"
                                onClicked: root.setField(root.selected, "bcl",
                                    !root.channelAt(root.selected).bcl)
                            }
                            InspectorCycle {
                                label: "PTT-ID"
                                // Egzumer/F4HWN adds 4 (Apollo Quindar).
                                value: ["Off", "BOT", "EOT", "Both", "Apollo"][root.channelAt(root.selected).pttid]
                                onClicked: root.setField(root.selected, "pttid",
                                    (root.channelAt(root.selected).pttid + 1) %
                                    ((root.variant.indexOf("egzumer") >= 0
                                      || root.variant.indexOf("F4HWN") >= 0) ? 5 : 4))
                            }
                            InspectorField {
                                visible: root.radio === "uv5r"
                                label: "PTT CODE"
                                value: String(root.channelAt(root.selected).scode)
                                onEdited: (v) => {
                                    const code = parseInt(v, 10);
                                    if (!isNaN(code))
                                        root.setField(root.selected, "scode",
                                            Math.max(1, Math.min(15, code)));
                                }
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                    && root.variant.indexOf("F4HWN") >= 0
                                label: "TX LOCK"
                                value: root.channelAt(root.selected).tx_lock ? "on" : "off"
                                onClicked: root.setField(root.selected, "tx_lock",
                                    !root.channelAt(root.selected).tx_lock)
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                label: "SCAN LISTS"
                                value: ["None", "1", "2", "1+2", "3", "1+3", "2+3", "1+2+3"][root.channelAt(root.selected).scanlists]
                                onClicked: root.setField(root.selected, "scanlists",
                                    (root.channelAt(root.selected).scanlists + 1) %
                                    (root.variant.indexOf("F4HWN") >= 0 ? 8 : 4))
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                label: "STEP kHz"
                                value: root.channelAt(root.selected).step
                                onClicked: root.cycle(root.selected, "step",
                                    ["2.50", "5.00", "6.25", "10.00", "12.50", "25.00"])
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                label: "SCRAMBLER"
                                value: root.channelAt(root.selected).scrambler === 0
                                    ? "off" : String(root.channelAt(root.selected).scrambler)
                                onClicked: root.setField(root.selected, "scrambler",
                                    (root.channelAt(root.selected).scrambler + 1) % 11)
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                label: "FREQ REV"
                                value: root.channelAt(root.selected).frev ? "on" : "off"
                                onClicked: root.setField(root.selected, "frev",
                                    !root.channelAt(root.selected).frev)
                            }
                            InspectorCycle {
                                visible: root.radio === "uvk5"
                                label: "DTMF DEC"
                                value: root.channelAt(root.selected).dtmf_decode ? "on" : "off"
                                onClicked: root.setField(root.selected, "dtmf_decode",
                                    !root.channelAt(root.selected).dtmf_decode)
                            }
                            Item { Layout.fillWidth: true }
                        }
                    }
                }

                // status strip
                Rectangle {
                    Layout.fillWidth: true
                    Layout.topMargin: 10
                    implicitHeight: 44
                    color: ink
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 18
                        anchors.rightMargin: 18
                        spacing: 3
                        Item { Layout.fillHeight: true }
                        Text {
                            Layout.fillWidth: true
                            text: root.status
                            color: textMuted
                            font.family: sans
                            font.pixelSize: 13
                            elide: Text.ElideRight
                            maximumLineCount: 1
                        }
                        Rectangle {
                            Layout.fillWidth: true
                            height: 3
                            radius: 2
                            color: hairline
                            visible: root.progress >= 0
                            Rectangle {
                                width: parent.width * Math.max(0, root.progress)
                                height: parent.height
                                radius: 2
                                color: copper
                            }
                        }
                        Item { Layout.fillHeight: true }
                    }
                }
            }
        }

        // confirm overlay
        Rectangle {
            anchors.fill: parent
            color: "#0a0b10"
            opacity: root.confirmAction !== "" ? 0.72 : 0
            visible: opacity > 0
            MouseArea { anchors.fill: parent }
        }
        Rectangle {
            anchors.centerIn: parent
            width: 520
            implicitHeight: confirmCol.implicitHeight + 40
            radius: 14
            color: panel
            border.color: copperDim
            border.width: 1
            visible: root.confirmAction !== ""

            ColumnLayout {
                id: confirmCol
                anchors.fill: parent
                anchors.margins: 20
                spacing: 13
                Text {
                    text: root.confirmTitle
                    color: textMain
                    font.family: sans
                    font.pixelSize: 18
                    font.bold: true
                }
                Text {
                    Layout.fillWidth: true
                    text: root.confirmBody
                    color: textMuted
                    font.family: sans
                    font.pixelSize: 14
                    wrapMode: Text.WordWrap
                    lineHeight: 1.3
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 10
                    Item { Layout.fillWidth: true }
                    RailButton {
                        Layout.preferredWidth: 120
                        label: "Cancel"
                        onClicked: root.confirmAction = ""
                    }
                    RailButton {
                        Layout.preferredWidth: 190
                        label: root.confirmLabel
                        primary: true
                        onClicked: root.doConfirm()
                    }
                }
            }
        }
    }

    // ---- grid/inspector cell components ----
    component CellInput: Rectangle {
        property alias text: input.text
        property string placeholder: ""
        property int maxLen: 0
        property bool upper: false
        signal edited(string value)
        signal focused()
        height: 27
        radius: 5
        color: input.activeFocus ? ink : "transparent"
        border.color: input.activeFocus ? copper : "transparent"
        border.width: 1
        TextInput {
            id: input
            anchors.fill: parent
            anchors.leftMargin: 6
            anchors.rightMargin: 4
            verticalAlignment: TextInput.AlignVCenter
            color: textMain
            font.family: mono
            font.pixelSize: 13
            clip: true
            maximumLength: parent.maxLen > 0 ? parent.maxLen : 32767
            onEditingFinished: parent.edited(text)
            onActiveFocusChanged: if (activeFocus) parent.focused()
        }
        Text {
            anchors.left: parent.left
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            text: placeholder
            color: textFaint
            font.family: mono
            font.pixelSize: 12
            visible: input.text === ""
        }
    }

    component CycleCell: Rectangle {
        property string text: ""
        signal clicked()
        height: 27
        radius: 5
        color: mouse.containsMouse ? cardHi : "transparent"
        Text {
            anchors.left: parent.left
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            text: parent.text
            color: textMain
            font.family: mono
            font.pixelSize: 13
        }
        MouseArea {
            id: mouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: parent.clicked()
        }
    }

    component InspectorField: ColumnLayout {
        property string label: ""
        property string value: ""
        signal edited(string value)
        spacing: 4
        onValueChanged: innerField.text = value
        SectionLabel { text: label }
        Field {
            id: innerField
            Layout.preferredWidth: 76
            text: value
            onEdited: (v) => parent.edited(v)
        }
    }

    component InspectorCycle: ColumnLayout {
        property string label: ""
        property string value: ""
        signal clicked()
        spacing: 4
        SectionLabel { text: label }
        Rectangle {
            Layout.preferredWidth: 86
            height: 34
            radius: 7
            color: ink
            border.color: hairline
            border.width: 1
            Text {
                anchors.centerIn: parent
                text: value
                color: textMain
                font.family: mono
                font.pixelSize: 13
            }
            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: parent.clicked()
            }
        }
    }
}
