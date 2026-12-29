//dot2apc20 v 1.3 by Krzysztof Korzeniowski
//modded by Vampir8
var mode = 2; //(mode 1 off/orange/green, mode 2 off/green/blink, mode 3 off/off/green
var sessionnr = 0;
var pageIndex = 0;
//var wing = 1;
var request = 0;
var encodervalue = 0.5;
var dupa = 100;
var shift = 0;
// Aktualne przypisanie 8 enkoderów z Programmera dot2
var dot2Encoders = ["", "", "", "", "", "", "", ""];
var dot2EncoderResolutions = [0, 0, 0, 0, 0, 0, 0, 0];
var apc40EncoderLastValues = [];
var apc40EncoderRecenterPending = [];
var lastEncoderMapping = null;
var currentEncoderFeature = null;
var currentEncoderFeatureKey = null;
var currentEncoderPresetName = "";
var currentEncoderPage = 0;
var encoderPageManual = false;
var pendingEncoderAttributeId = null;
var presetTypesState = null;

function mergePresetTypesUpdate(target, update) {
  if (!target || !update || typeof target !== "object" || typeof update !== "object") {
    return false;
  }
  if (Array.isArray(target) !== Array.isArray(update) ||
      (Array.isArray(update) && target.length !== update.length) ||
      (update.np !== undefined && target.np !== undefined && update.np !== target.np)) {
    return false;
  }
  var keys = Object.keys(update);
  for (var keyIndex = 0; keyIndex < keys.length; keyIndex++) {
    var key = keys[keyIndex];
    if (key === "__proto__" || key === "constructor" || key === "prototype") {
      continue;
    }
    var value = update[key];
    if (value && typeof value === "object") {
      if (!mergePresetTypesUpdate(target[key], value)) {
        return false;
      }
    } else {
      target[key] = value;
    }
  }
  return true;
}

function initializeAPC40Encoders() {
  apc40EncoderLastValues = [];
  apc40EncoderRecenterPending = [];
  for (var encoderIndex = 0; encoderIndex < 8; encoderIndex++) {
    apc40EncoderLastValues[encoderIndex] = 64;
    output40.send("cc", {
      controller: 16 + encoderIndex,
      value: 64,
      channel: 0
    });
  }
}

function getAPC40EncoderDelta(msg) {
  var encoderIndex = msg.controller - 16;
  var stateIndex = msg.channel * 8 + encoderIndex;
  var previousValue = apc40EncoderLastValues[stateIndex];
  var delta = 0;

  if (typeof previousValue === "number") {
    if (apc40EncoderRecenterPending[stateIndex] &&
        Math.abs(msg.value - 64) <= Math.abs(msg.value - previousValue)) {
      previousValue = 64;
      apc40EncoderRecenterPending[stateIndex] = false;
    }
    delta = msg.value - previousValue;
  }
  apc40EncoderLastValues[stateIndex] = msg.value;

  if (!apc40EncoderRecenterPending[stateIndex] &&
      (msg.value <= 16 || msg.value >= 111)) {
    apc40EncoderRecenterPending[stateIndex] = true;
    output40.send("cc", {
      controller: msg.controller,
      value: 64,
      channel: msg.channel
    });
  }

  return delta;
}

function updateAPC40EncoderMapping() {
  if (!currentEncoderFeature) {
    return;
  }
  var attributes = currentEncoderFeature.att;
  var pageCount = Math.max(1, Math.ceil(attributes.length / 4));
  currentEncoderPage = Math.max(0, Math.min(currentEncoderPage, pageCount - 1));
  var nextEncoders = ["", "", "", "", "", "", "", ""];
  var nextResolutions = [0, 0, 0, 0, 0, 0, 0, 0];
  for (var encoderIndex = 0; encoderIndex < 8; encoderIndex++) {
    var attribute = attributes[currentEncoderPage * 4 + encoderIndex];
    if (attribute) {
      nextEncoders[encoderIndex] = attribute.n;
      if (attribute.encoder_resolution === 1 || attribute.encoder_resolution === 2) {
        nextResolutions[encoderIndex] = attribute.encoder_resolution;
      }
    }
  }
  dot2Encoders = nextEncoders;
  dot2EncoderResolutions = nextResolutions;
  var encoderMapping = JSON.stringify([
    currentEncoderFeatureKey, currentEncoderPage, pageCount, nextEncoders
  ]);
  if (encoderMapping !== lastEncoderMapping) {
    console.log(
      "ENCODERS:", currentEncoderPresetName, "|",
      "PAGE:", (currentEncoderPage + 1) + "/" + pageCount, "|",
      "ENC1:", dot2Encoders[0] || "brak", "|",
      "ENC2:", dot2Encoders[1] || "brak", "|",
      "ENC3:", dot2Encoders[2] || "brak", "|",
      "ENC4:", dot2Encoders[3] || "brak", "|",
      "ENC5:", dot2Encoders[4] || "brak", "|",
      "ENC6:", dot2Encoders[5] || "brak", "|",
      "ENC7:", dot2Encoders[6] || "brak", "|",
      "ENC8:", dot2Encoders[7] || "brak"
    );
    lastEncoderMapping = encoderMapping;
  }
}

function changeAPC40EncoderPage(pageSteps) {
  if (!currentEncoderFeature || client.readyState !== 1 || sessionnr === 0) {
    return;
  }
  var pageCount = Math.max(1, Math.ceil(currentEncoderFeature.att.length / 4));
  var nextPage = Math.max(0, Math.min(currentEncoderPage + pageSteps, pageCount - 1));
  if (nextPage === currentEncoderPage) {
    return;
  }
  var attribute = currentEncoderFeature.att[nextPage * 4];
  if (!attribute || typeof attribute.i !== "number" || !isFinite(attribute.i)) {
    presetTypesFullNeeded = true;
    return;
  }
  encoderPageManual = true;
  pendingEncoderAttributeId = attribute.i;
  currentEncoderPage = nextPage;
  client.send(JSON.stringify({
    requestType: "command",
    command: "ATT " + attribute.i,
    session: sessionnr,
    maxRequests: 0
  }));
  presetTypesFullNeeded = true;
  updateAPC40EncoderMapping();
}

function handleAPC40Encoder(msg) {
  var encoderIndex = msg.controller - 16;
  var delta = getAPC40EncoderDelta(msg);

  var encoderName = dot2Encoders[encoderIndex];
  if (delta === 0 || !encoderName || client.readyState !== 1 || sessionnr === 0) {
    return;
  }

  console.log(
    "APC40 ENC" + (encoderIndex + 1) + " -> DOT2:",
    encoderName, "MIDI:", msg.value, "DELTA:", delta
  );
  client.send(JSON.stringify({
    requestType: "encoder",
    name: encoderName,
    value: delta * 0.15,
    resolution: dot2EncoderResolutions[encoderIndex],
    session: sessionnr,
    maxRequests: 0
  }));
}

// -----------------------------------------------------------------------------
// DOT2 COMMAND MODE
// Shift + A = MOVE
// Shift + B = COPY
// Shift + C = DELETE
// Shift + D = EDIT
//
// W command mode: click executor source, then target.
// DELETE / EDIT: click one executor.
// ESC / OOPS: cancel command mode.
// -----------------------------------------------------------------------------
var commandMode = null;       // null | move | copy | delete | edit
var commandSourceExec = null;

function commandModeStart(mode) {
  commandMode = mode;
  commandSourceExec = null;
  console.log("DOT2 command mode: " + mode.toUpperCase());
}

function commandModeCancel() {
  if (commandMode !== null || commandSourceExec !== null) {
    console.log("DOT2 command mode cancelled");
  }
  commandMode = null;
  commandSourceExec = null;
}

// Returns the dot2 executor number represented by an APC20/APC40 executor button.
// button.index contains dot2's zero-based execIndex, while Command Line uses
// the displayed executor number, hence +1.
function getExecutorNumber(inputName, note, channel) {
  var row = null;

  // Executor rows: Clip Stop, Clip 1, Clip 2, Clip 3, Clip 4, Clip 5
  if (note === 52) row = 5;
  if (note >= 53 && note <= 57) row = note - 53;

  if (row === null) return null;

  var index = channel;
  if (inputName === "APC40") index += 8;

  if (index < 0 || index >= button.index[row].length) return null;

  var execIndex = button.index[row][index];
  if (typeof execIndex !== "number") return null;

  return execIndex + 1;
}

// Handles executor clicks while one of the command modes is active.
// Returns true when the click has been consumed by command mode.
function handleCommandExecutorClick(inputName, msg) {
  if (commandMode === null) return false;

  var execNumber = getExecutorNumber(inputName, msg.note, msg.channel);
  if (execNumber === null) return false;

  if (commandMode === "move" || commandMode === "copy") {
    if (commandSourceExec === null) {
      commandSourceExec = execNumber;
      console.log(
        commandMode.toUpperCase() + " source executor: " + commandSourceExec +
        " - select target executor"
      );
      return true;
    }

    if (commandSourceExec === execNumber) {
      console.log("Source and target executor are the same - cancelled");
      commandModeCancel();
      return true;
    }

    var command;

    if (commandMode === "move") {
      command = "Move Exec " + commandSourceExec + " At " + execNumber + " Please";
    } else {
      command = "Copy Exec " + commandSourceExec + " At Exec " + execNumber + " Please";
    }

    sendDot2Command(command);
    console.log(command);
    commandModeCancel();
    return true;
  }

  if (commandMode === "delete") {
    var deleteCommand = "Delete Executor " + execNumber + " Please";
    sendDot2Command(deleteCommand);
    console.log(deleteCommand);
    commandModeCancel();
    return true;
  }

  if (commandMode === "edit") {
    var editCommand = "Edit Exec " + execNumber + " Please";
    sendDot2Command(editCommand);
    console.log(editCommand);
    commandModeCancel();
    return true;
  }

  return false;
}

function sendDot2Command(command) {
  if (!client || client.readyState !== client.OPEN) {
    console.log("DOT2 command not sent - WebSocket not ready: " + command);
    return false;
  }

  client.send(
    JSON.stringify({
      command: command,
      session: sessionnr,
      requestType: "command",
      maxRequests: 0,
    })
  );
  return true;
}

var button = JSON.parse(
  '{"index":[[315,314,313,312,311,310,309,308,307,306,305,304,303,302,301,300],[415,414,413,412,411,410,409,408,407,406,405,404,403,402,401,400],[515,514,513,512,511,510,509,508,507,506,505,504,503,502,501,500],[615,614,613,612,611,610,609,608,607,606,605,604,603,602,601,600],[715,714,713,712,711,710,709,708,707,706,705,704,703,702,701,700],[815,814,813,812,811,810,809,808,807,806,805,804,803,802,801,800],[121,120,119,118,117,116,115,114,113,112,111,110,109,108,107,106],[221,220,219,218,217,216,215,214,213,212,211,210,209,208,207,206]]}'
);
var exec = JSON.parse(
  '{"index":[[5,4,3,2,1,0,0,0],[13,12,11,10,9,8,7,6],[21,20,19,18,17,16,15,14]]}'
);

function interval() {
  /*if (wing == 2) {
    if (
      request === 1 ||
      request === 3 ||
      request === 5 ||
      request === 7 ||
      request === 9
    ) {
      //client.send('{"realtime":false,"responseType":"getdata","data":[{"set":"0"}],"worldIndex":0}');
      client.send(
        '{"requestType":"playbacks","startIndex":[308,408,508,608,708,808],"itemsCount":[16,16,16,16,16,16],"pageIndex":' +
          pageIndex +
          ',"itemsType":[3,3,3,3,3,3],"view":3,"execButtonViewMode":2,"buttonsViewMode":0,"session":' +
          sessionnr +
          ',"maxRequests":1}'
      );
    } else {
      //client.send('{"realtime":false,"responseType":"getdata","data":[{"set":"0"}],"worldIndex":0}');
      client.send(
        '{"requestType":"playbacks","startIndex":[1,101,206],"itemsCount":[22,16,16],"pageIndex":' +
          pageIndex +
          ',"itemsType":[2,3,3],"view":2,"execButtonViewMode":1,"buttonsViewMode":0,"session":' +
          sessionnr +
          ',"maxRequests":1}'
      );
    }
  }*/

  //if (wing == 1) {
    if (request === 2 || request === 4 || request === 6 || request === 8) {
      //client.send('{"realtime":false,"responseType":"getdata","data":[{"set":"0"}],"worldIndex":0}');
      client.send(
        '{"requestType":"playbacks","startIndex":[0,106,206],"itemsCount":[22,16,16],"pageIndex":' +
          pageIndex +
          ',"itemsType":[2,3,3],"view":2,"execButtonViewMode":1,"buttonsViewMode":0,"session":' +
          sessionnr +
          ',"maxRequests":1}'
      );
    } else {
      //client.send('{"realtime":false,"responseType":"getdata","data":[{"set":"0"}],"worldIndex":0}');
      client.send(
        '{"requestType":"playbacks","startIndex":[300,400,500,600,700,800],"itemsCount":[16,16,16,16,16,16],"pageIndex":' +
          pageIndex +
          ',"itemsType":[3,3,3,3,3,3],"view":3,"execButtonViewMode":2,"buttonsViewMode":0,"session":' +
          sessionnr +
          ',"maxRequests":1}'
      );
    }
  //}
}

function sleep(time, callback) {
  var stop = new Date().getTime();
  while (new Date().getTime() < stop + time) {}
  callback();
}

var easymidi = require("easymidi");

function midiclear() {
  for (i = 0; i < 90; i++) {
    output20.send("noteon", { note: i, velocity: 0, channel: 0 });
    output40.send("noteon", { note: i, velocity: 0, channel: 0 });
    //sleep(10, function () { });
  }
  for (i = 0; i <= 7; i++) {
    output20.send("noteon", { note: 48, velocity: 0, channel: i });
    output20.send("noteon", { note: 49, velocity: 0, channel: i });
    output20.send("noteon", { note: 50, velocity: 0, channel: i });
    output20.send("noteon", { note: 51, velocity: 0, channel: i });
    output20.send("noteon", { note: 52, velocity: 0, channel: i });
    output20.send("noteon", { note: 53, velocity: 0, channel: i });
    output20.send("noteon", { note: 54, velocity: 0, channel: i });
    output20.send("noteon", { note: 55, velocity: 0, channel: i });
    output20.send("noteon", { note: 56, velocity: 0, channel: i });
    output20.send("noteon", { note: 57, velocity: 0, channel: i });
    output40.send("noteon", { note: 48, velocity: 0, channel: i });
    output40.send("noteon", { note: 49, velocity: 0, channel: i });
    output40.send("noteon", { note: 50, velocity: 0, channel: i });
    output40.send("noteon", { note: 51, velocity: 0, channel: i });
    output40.send("noteon", { note: 52, velocity: 0, channel: i });
    output40.send("noteon", { note: 53, velocity: 0, channel: i });
    output40.send("noteon", { note: 54, velocity: 0, channel: i });
    output40.send("noteon", { note: 55, velocity: 0, channel: i });
    output40.send("noteon", { note: 56, velocity: 0, channel: i });
    output40.send("noteon", { note: 57, velocity: 0, channel: i });
  }
  return;
}

console.log("MIDI inputs:");

console.log(easymidi.getInputs());

console.log("MIDI output20s:");

console.log(easymidi.getOutputs());

/*
sleep(1000, function() {
   // executes after one second, and blocks the thread
});
*/
var output20 = new easymidi.Output("Akai APC20 2");

output20.send(
  "sysex",
  [0xf0, 0x47, 0x7f, 0x7b, 0x60, 0x00, 0x04, 0x42, 0x08, 0x02, 0x01, 0xf7]
); //APC20 mode2

var output40 = new easymidi.Output("Akai APC40 1");

output40.send(
  "sysex",
  [0xf0, 0x47, 0x00, 0x73, 0x60, 0x00, 0x04, 0x42, 0x08, 0x04, 0x01, 0xf7]
); //APC40 mode2

output20.close();
output40.close();

var input20 = new easymidi.Input("Akai APC20 1");
var input40 = new easymidi.Input("Akai APC40 0");
//var dmx1 = new easymidi.Input("DMX 2");
var output20 = new easymidi.Output("Akai APC20 2");
var output40 = new easymidi.Output("Akai APC40 1");

sleep(1000, function () {
  // executes after one second, and blocks the thread
});

midiclear();

for (var i = 1; i == 7; i++) {
  output20.send("noteon", {
    note: 51,
    velocity: 0,
    channel: i,
  });
}

for (var i = 0; i == 7; i++) {
  output40.send("noteon", {
    note: 51,
    velocity: 0,
    channel: i,
  });
}

//send fader pos do dot2
input20.on("cc", function (msg) {
  // faders 1-8
  if (msg.controller == 7) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[2][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }

  //enkoder cue level
  if (msg.controller == 47) {
    if (msg.value < 64) {
      client.send(
        '{"requestType":"encoder","name":"TILT","value":' +
          msg.value * 0.15 +
          ',"session":' +
          sessionnr +
          ',"maxRequests":0}'
      );
    }
    if (msg.value > 64) {
      client.send(
        '{"requestType":"encoder","name":"TILT","value":' +
          (128 - msg.value) * -0.15 +
          ',"session":' +
          sessionnr +
          ',"maxRequests":0}'
      );
    }

    //client.send('{"command":"Page ' + (pageIndex + 1) + '","session":' + sessionnr + ',"requestType":"command","maxRequests":0}');
  }
  // master fader
  if (msg.controller == 14) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[0][5] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});

//send fader pos do dot2
input40.on("cc", function (msg) {
  // faders 1-8
  if (msg.controller == 7) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[1][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }

  if (msg.controller >= 16 && msg.controller <= 23) {
    handleAPC40Encoder(msg);
    return;
  }
  // master fader
  if (msg.controller == 14) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.8;
    }

    client.send(
      '{"command":"SpecialMaster 2.1 At ' +
        faderValue +
        '","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  //enkoder cue level
  if (msg.controller == 47) {
    if (msg.value < 64) {
      client.send(
        '{"requestType":"encoder","name":"PAN","value":' +
          msg.value * 0.15 +
          ',"session":' +
          sessionnr +
          ',"maxRequests":0}'
      );
    }
    if (msg.value > 64) {
      client.send(
        '{"requestType":"encoder","name":"PAN","value":' +
          (128 - msg.value) * -0.15 +
          ',"session":' +
          sessionnr +
          ',"maxRequests":0}'
      );
    }
  }

  // track knob 4
  /*
    if (msg.controller == 51) {
        if (msg.value <= 2) {
          faderValue = 0;
        } else {
          faderValue = (msg.value - 2) * 0.008;
        }
            link.bpm = msg.value * 2;
          //output40.send("cc", { controller: 51, value: msg.value, channel: 0 });
      }*/
  // track knob 5
  if (msg.controller == 52) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[0][0] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
    output40.send("cc", { controller: 52, value: msg.value, channel: 0 });
  }
  // track knob 6
  if (msg.controller == 53) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[0][1] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
    output40.send("cc", { controller: 53, value: msg.value, channel: 0 });
  }
  // track knob 7
  if (msg.controller == 54) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }
    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[0][2] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
    output40.send("cc", { controller: 54, value: msg.value, channel: 0 });
  }
  // track knob 8
  if (msg.controller == 55) {
    if (msg.value <= 2) {
      faderValue = 0;
    } else {
      faderValue = (msg.value - 2) * 0.008;
    }

    client.send(
      '{"requestType":"playbacks_userInput","execIndex":' +
        exec.index[0][3] +
        ',"pageIndex":' +
        pageIndex +
        ',"faderValue":' +
        faderValue +
        ',"type":1,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
    output40.send("cc", { controller: 55, value: msg.value, channel: 0 });
  }

  /*if (msg.controller == 47) {
          if (msg.value == 2) {
              output40.send('noteon', {
                  note: 51
                  , velocity: 0
                  , channel: pageIndex
              });
              pageIndex++;
              if (pageIndex == 8 ){pageIndex = 7;}  //if (pageIndex == 1001 ){pageIndex = 1000;}
              
          }
          if (msg.value == 126) {
              output40.send('noteon', {
                  note: 51
                  , velocity: 0
                  , channel: pageIndex
              });
              pageIndex--;
              if (pageIndex < 0 ){pageIndex = 0;}
          }
          output40.send('noteon', {
              note: 51
              , velocity: 1
              , channel: pageIndex
          });
          client.send('{"command":"Page ' + (pageIndex + 1) + '","session":' + sessionnr + ',"requestType":"command","maxRequests":0}');
      }*/
});

/*
dmx1.on("noteon", function (msg) {

  console.log(
    "Channel: " +
      msg.channel +
      " Note: " +
      msg.note +
      " Velocity: " +
      msg.velocity
  );

 // buttons scene lunch 414,413
  if (msg.note = 45) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][1] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note = 47) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][2] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});

dmx1.on("noteoff", function (msg) {
  // buttons scene lunch
  if (msg.note = 45) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][1] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note = 47) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][2] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});*/

input20.on("noteon", function (msg) {
  if (handleCommandExecutorClick("APC20", msg)) return;

  // button record arm
  if (msg.note == 48) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[2][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":1,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button solo
  if (msg.note == 49) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[7][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button activator
  if (msg.note == 50) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[6][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // buttons track section
  if (msg.note == 51) {
    output20.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    output40.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    output20.send("noteon", {
      note: 51,
      velocity: 0,
      channel: pageIndex,
    });

    output40.send("noteon", {
      note: 51,
      velocity: 0,
      channel: pageIndex - 8,
    });

    pageIndex = msg.channel;

    output20.send("noteon", {
      note: 51,
      velocity: 1,
      channel: pageIndex,
    });
    client.send(
      '{"command":"Clear ; Page ' +
        (pageIndex + 1) +
        '; Group $faderpage","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
    //client.send('{"command":"ClearSelection ; Page 2; Select Group $faderpage","session":' + sessionnr + ',"requestType":"command","maxRequests":0}');
  }
  // button clip stop
  if (msg.note == 52) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 1
  if (msg.note == 53) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 2
  if (msg.note == 54) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[1][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 3
  if (msg.note == 55) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[2][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 4
  if (msg.note == 56) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[3][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 5
  if (msg.note == 57) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[4][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // buttons track section
  if (msg.note == 80) {
    output20.send("noteoff", { note: 51, velocity: 0, channel: pageIndex });
    output40.send("noteoff", { note: 51, velocity: 0, channel: pageIndex - 8 });
    output20.send("noteon", { note: 80, velocity: 1, channel: 0 });
    output40.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    pageIndex = 16;
    client.send(
      '{"command":"Clear ; Page 17; Group $faderpage","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  // buttons scene lunch
  if (msg.note >= 82 && msg.note <= 86) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[msg.note - 82][7] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button master
  if (msg.note == 81) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][7] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});

input40.on("noteon", function (msg) {
  // Shift + A/B/C/D are command-mode shortcuts.
  // A=Move, B=Copy, C=Delete, D=Edit.
  if (shift === 1) {
    if (msg.note === 58) {
      commandModeStart("move");
      return;
    }
    if (msg.note === 59) {
      commandModeStart("copy");
      return;
    }
    if (msg.note === 60) {
      commandModeStart("delete");
      return;
    }
    if (msg.note === 61) {
      commandModeStart("edit");
      return;
    }
  }

  // ESC cancels any active command mode.
  if (msg.note === 92) {
    commandModeCancel();
  }

  // OOPS shortcut: APC40 note 91 while not using Shift.
  if (msg.note === 91 && commandMode !== null) {
    commandModeCancel();
    return;
  }

  if (msg.note === 91 || msg.note === 93) {
    if (msg.velocity > 0 && shift !== 1 && commandMode === null) {
      changeAPC40EncoderPage(msg.note === 91 ? -1 : 1);
    }
    return;
  }

  if (handleCommandExecutorClick("APC40", msg)) return;

  console.log(
    "Channel: " +
      msg.channel +
      " Note: " +
      msg.note +
      " Velocity: " +
      msg.velocity
  );
  // button right
  if (msg.note == 96) {
    client.send(
      '{"requestType":"encoder","name":"PAN","value":' +
        encodervalue +
        ',"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button left
  if (msg.note == 97) {
    client.send(
      '{"requestType":"encoder","name":"PAN","value":' +
        -1 * encodervalue +
        ',"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button up
  if (msg.note == 94) {
    client.send(
      '{"requestType":"encoder","name":"TILT","value":' +
        encodervalue +
        ',"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button down
  if (msg.note == 95) {
    client.send(
      '{"requestType":"encoder","name":"TILT","value":' +
        -1 * encodervalue +
        ',"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button stop
  if (msg.note == 92) {
    if (commandMode !== null || commandSourceExec !== null) {
      commandModeCancel();
      return;
    }
    client.send(
      '{"command":"Clear","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  //if (msg.note == 91) {client.send('{"command":"Store DefGoForward","session":' + sessionnr + ',"requestType":"command","maxRequests":0}');}
  // button record arm
  if (msg.note == 48) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[1][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":1,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button solo
  if (msg.note == 49) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[7][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button activator
  if (msg.note == 50) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[6][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // track selections
  if (msg.note == 51) {
    output20.send("noteoff", { note: 51, velocity: 0, channel: pageIndex });
    output40.send("noteoff", { note: 51, velocity: 0, channel: pageIndex - 8 });
    output20.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    output40.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    pageIndex = msg.channel + 8;
    output40.send("noteon", { note: 51, velocity: 1, channel: pageIndex - 8 });
    client.send(
      '{"command":"Clear ; Page ' +
        (pageIndex + 1) +
        '; Group $faderpage","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  // button stop clip
  if (msg.note == 52) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 1
  if (msg.note == 53) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 2
  if (msg.note == 54) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[1][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 3
  if (msg.note == 55) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[2][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 4
  if (msg.note == 56) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[3][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 5
  if (msg.note == 57) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[4][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button master
  if (msg.note == 80) {
    output20.send("noteoff", { note: 51, velocity: 0, channel: pageIndex });
    output40.send("noteoff", { note: 51, velocity: 0, channel: pageIndex - 8 });
    output20.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    output40.send("noteon", { note: 80, velocity: 1, channel: 0 });
    pageIndex = 17;                                                           
    client.send(
      '{"command":"Clear ; Page 18; Group $faderpage","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }

  if (msg.note >= 62 && msg.note <= 65) {
    output20.send("noteoff", { note: 51, velocity: 0, channel: pageIndex });
    output40.send("noteoff", { note: 51, velocity: 0, channel: pageIndex - 8 });
    output20.send("noteoff", { note: 80, velocity: 1, channel: 0 });
    output40.send("noteon", { note: 80, velocity: 1, channel: 0 });
    pageIndex = msg.note - 62 + 18;
    client.send(
      '{"command":"Clear ; Page '+ (pageIndex + 1) +'","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  //buttons scene lunch
  if (msg.note >= 82 && msg.note <= 86) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[msg.note - 82][15] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button stop all
  if (msg.note == 81) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][15] +
        ',"pageIndex":16,"buttonId":0,"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // shift
  if (msg.note == 98) {
    shift = 1;
    console.log("Shift on");
  }
  // nudge -
  if (msg.note == 101) {
    encodervalue = 0.5;
    console.log("Encoder value: 0.5");
  }
  // nudge +
  if (msg.note == 100) {
    encodervalue = 5;
    console.log("Encoder value: 5");
  }
  // pan
  if (msg.note == 87) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[0][0] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":' + (1 - shift) + ',"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // send A
  if (msg.note == 88) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[0][1] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":' + (1 - shift) + ',"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // send B
  if (msg.note == 89) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[0][2] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":' + (1 - shift) + ',"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // Send C
  if (msg.note == 90) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[0][3] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":' + (1 - shift) + ',"pressed":true,"released":false,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});

input20.on("noteoff", function (msg) {
  // button record arm
  if (msg.note == 48) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[2][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":1,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button solo
  if (msg.note == 49) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[7][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button activator
  if (msg.note == 50) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[6][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button stop clip
  if (msg.note == 52) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 1
  if (msg.note == 53) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 2
  if (msg.note == 54) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[1][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 3
  if (msg.note == 55) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[2][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 4
  if (msg.note == 56) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[3][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button clip 5
  if (msg.note == 57) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[4][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // button master
  if (msg.note == 81) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][7] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // buttons scene lunch
  if (msg.note >= 82 && msg.note <= 86) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[msg.note - 82][7] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
});

input40.on("noteoff", function (msg) {
  if (msg.note == 48) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        exec.index[1][msg.channel] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":1,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 49) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[7][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 50) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[6][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 52) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 53) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[0][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 54) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[1][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 55) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[2][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 56) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[3][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 57) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[4][msg.channel + 8] +
        ',"pageIndex":' +
        pageIndex +
        ',"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note == 81) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[5][15] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  if (msg.note >= 82 && msg.note <= 86) {
    client.send(
      '{"requestType":"playbacks_userInput","cmdline":"","execIndex":' +
        button.index[msg.note - 82][15] +
        ',"pageIndex":16,"buttonId":0,"pressed":false,"released":true,"type":0,"session":' +
        sessionnr +
        ',"maxRequests":0}'
    );
  }
  // shift
  if (msg.note == 98) {
    shift = 0;
    console.log("Shift off");
  }
  // nudge -
  if (msg.note == 101) {
    encodervalue = 1;
    console.log("Encoder value: 1");
  }
  // nudge +
  if (msg.note == 100) {
    encodervalue = 1;
    console.log("Encoder value: 1");
  }
  // <<
  if (msg.note == 60) {
    client.send(
      '{"command":"Previous","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
  // >>
  if (msg.note == 61) {
    client.send(
      '{"command":"Next","session":' +
        sessionnr +
        ',"requestType":"command","maxRequests":0}'
    );
  }
});

//WEBSOCKET-------------------
var W3CWebSocket = require("websocket").w3cwebsocket;

var client = new W3CWebSocket("ws://localhost:80/");

client.onerror = function () {
  console.log("Connection Error");
};

client.onopen = function () {
  console.log("WebSocket Client Connected");
};

client.onclose = function () {
  clearInterval(presetTypesTimer);
  clearInterval(playbackTimer);
  presetTypesTimer = null;
  playbackTimer = null;
  presetTypesFullNeeded = false;
  presetTypesState = null;
  pendingEncoderAttributeId = null;
  currentEncoderFeature = null;
  currentEncoderFeatureKey = null;
  dot2Encoders = ["", "", "", "", "", "", "", ""];
  console.log("echo-protocol Client Closed");
};

var lastPresetType = null;
var presetTypesTimer = null;
var playbackTimer = null;
var presetTypesFullNeeded = false;

function requestPresetTypesFull() {
  if (client.readyState !== 1 || sessionnr === 0) {
    return;
  }

  presetTypesFullNeeded = false;
  client.send(JSON.stringify({
    requestType: "presetTypes",
    type: "full",
    session: sessionnr,
    maxRequests: 1
  }));
}

function requestPresetTypesUpdate() {

  if (client.readyState !== 1 || sessionnr === 0) {
    return;
  }

  client.send(JSON.stringify({
    requestType: "presetTypes",
    type: "update",
    session: sessionnr,
    maxRequests: 1
  }));
  if (presetTypesFullNeeded) {
    requestPresetTypesFull();
  }
}

client.onmessage = function (e) {
  request = request + 1;
  //console.log ("Request "+ request);
  if (request >= 9) {
    client.send('{"session":' + sessionnr + "}");

    client.send(
      '{"requestType":"getdata","data":"set","session":' +
        sessionnr +
        ',"maxRequests":1}'
    );

    request = 0;
  }

  if (typeof e.data === "string") {
    //console.log("Received: '" + e.data + "'");
    //console.log("-----------------");
    //console.log(e.data);

    obj = JSON.parse(e.data);

    if (obj.status == "server ready") {
      client.send('{"session":0}');
    }
    if (obj.forceLogin === true) {
      sessionnr = obj.session; //2c18e486683a3db1e645ad8523223b72
      client.send(
        '{"requestType":"login","username":"remote","password":"2c18e486683a3db1e645ad8523223b72","session":' +
          obj.session +
          ',"maxRequests":10}'
      );
    }

    if (obj.session) {
      sessionnr = obj.session;
    }

    if (obj.responseType == "login" && obj.result === true) {
      console.log("DOT2: LOGIN OK");

      requestPresetTypesFull();

      if (presetTypesTimer === null) {
        initializeAPC40Encoders();
        presetTypesTimer = setInterval(requestPresetTypesUpdate, 200);
      }

      if (playbackTimer === null) {
        playbackTimer = setInterval(interval, 100);
      }
    }

    if (obj.responseType == "getdata") {
      //"data":[{"set":"0"}],"worldIndex":0}){
    }

    if (obj.responseType === "presetTypeList" ||
    obj.responseType === "presetTypes") {

    //console.log("\n===== DOT2 ENCODERS DATA =====");
    //console.log(JSON.stringify(obj, null, 2));
    //console.log("==============================\n");
}

if (obj.responseType === "presetTypes") {

  try {

    var presetTypes = obj.pre;

    if (!Array.isArray(presetTypes)) {
      presetTypesFullNeeded = true;
      return;
    }

    if (obj.type === "update") {
      if (!presetTypesState) {
        presetTypesFullNeeded = true;
        return;
      }
      var mergedPresetTypes = JSON.parse(JSON.stringify(presetTypesState));
      if (!mergePresetTypesUpdate(mergedPresetTypes, presetTypes)) {
        presetTypesFullNeeded = true;
        return;
      }
      presetTypesState = mergedPresetTypes;
    } else {
      presetTypesState = presetTypes;
    }
    presetTypes = presetTypesState;

    // Znajdź aktywny PresetType
    var selectedPresetType = presetTypes.find(function (pt) {
      return pt && pt.s === true;
    });

    if (!selectedPresetType) {
      presetTypesFullNeeded = true;
      return;
    }

if (
  typeof selectedPresetType.i === "number" &&
  isFinite(selectedPresetType.i) &&
  typeof selectedPresetType.np === "string" &&
  selectedPresetType.np.trim() !== ""
) {

  var currentPresetType = selectedPresetType.i;

  if (currentPresetType !== lastPresetType) {
    dot2Encoders = ["", "", "", "", "", "", "", ""];
    currentEncoderFeature = null;
    currentEncoderFeatureKey = null;
    currentEncoderPage = 0;
    encoderPageManual = false;
    pendingEncoderAttributeId = null;

    console.log(
      "CHANGE PRESETTYPE:",
      selectedPresetType.i,
      selectedPresetType.np
    );

    lastPresetType = currentPresetType;
  }
} else {
  presetTypesFullNeeded = true;
  return;
}

    // Znajdź aktywny Feature
    if (!Array.isArray(selectedPresetType.fea)) {
      presetTypesFullNeeded = true;
      return;
    }

    var selectedFeature = selectedPresetType.fea.find(function (fea) {
      return fea && fea.s === true;
    }) || selectedPresetType.fea[0];

    if (!selectedFeature) {
      presetTypesFullNeeded = true;
      return;
    }

    if (!Array.isArray(selectedFeature.att)) {
      presetTypesFullNeeded = true;
      return;
    }

    for (var attributeIndex = 0; attributeIndex < selectedFeature.att.length; attributeIndex++) {
      var featureAttribute = selectedFeature.att[attributeIndex];
      if (featureAttribute &&
          (typeof featureAttribute.n !== "string" || featureAttribute.n.trim() === "")) {
        presetTypesFullNeeded = true;
        return;
      }
    }

    var featureKey = JSON.stringify([currentPresetType, selectedFeature.i, selectedFeature.n]);
    if (featureKey !== currentEncoderFeatureKey) {
      currentEncoderPage = 0;
      encoderPageManual = false;
      pendingEncoderAttributeId = null;
    }
    currentEncoderFeatureKey = featureKey;
    currentEncoderFeature = selectedFeature;
    currentEncoderPresetName = selectedPresetType.np;

    // Znajdź aktywny atrybut
    var selectedAttributeIndex = -1;

    for (var i = 0; i < selectedFeature.att.length; i++) {
      if (selectedFeature.att[i] && selectedFeature.att[i].s === true) {
        selectedAttributeIndex = i;
        break;
      }
    }

    if (selectedAttributeIndex >= 0 &&
        selectedFeature.att[selectedAttributeIndex].i === pendingEncoderAttributeId) {
      pendingEncoderAttributeId = null;
      encoderPageManual = false;
    }
    if (!encoderPageManual) {
      currentEncoderPage = selectedAttributeIndex >= 0 ?
        Math.floor(selectedAttributeIndex / 4) : 0;
    }
    updateAPC40EncoderMapping();

  } catch (err) {

    console.log(
      "Błąd podczas odczytu enkoderów:",
      err
    );

  }
}

    if (obj.responseType == "playbacks") {
      //recive data from dot & set to APC

      if (obj.responseSubType == 3) {
        //if (mode == 2) {
          if (pageIndex == 16) {
            for (i = 0; i < 5; i++) {
              if (obj.itemGroups[i].items[8][0].isRun == 1) {
                m = 1;
              } else if (obj.itemGroups[i].items[8][0].i.c == "#000000") {
                m = 0;
              } else m = 1;

              output20.send("noteon", {
                note: 82 + i,
                velocity: m,
                channel: 0,
              });
            }
            for (i = 0; i < 5; i++) {
              if (obj.itemGroups[i].items[0][0].isRun == 1) {
                m = 1;
              } else if (obj.itemGroups[i].items[0][0].i.c == "#000000") {
                m = 0;
              } else m = 1;

              output40.send("noteon", {
                note: 82 + i,
                velocity: m,
                channel: 0,
              });
            }
          }
          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[0].items[i][0].isRun == 1) {
              m = 4;
            } else if (obj.itemGroups[0].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 3;

            if (i >= 8)
              output20.send("noteon", {
                note: 53,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 53,
                velocity: m,
                channel: 7 - i,
              });
          }
          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[1].items[i][0].isRun == 1) {
              m = 4;
            } else if (obj.itemGroups[1].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 3;

            if (i >= 8)
              output20.send("noteon", {
                note: 54,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 54,
                velocity: m,
                channel: 7 - i,
              });
          }

          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[2].items[i][0].isRun == 1) {
              m = 6;
            } else if (obj.itemGroups[2].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 5;

            if (i >= 8)
              output20.send("noteon", {
                note: 55,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 55,
                velocity: m,
                channel: 7 - i,
              });
          }

          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[3].items[i][0].isRun == 1) {
              m = 6;
            } else if (obj.itemGroups[3].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 5;

            if (i >= 8)
              output20.send("noteon", {
                note: 56,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 56,
                velocity: m,
                channel: 7 - i,
              });
          }

          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[4].items[i][0].isRun == 1) {
              m = 2;
            } else if (obj.itemGroups[4].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 1;

            if (i >= 8)
              output20.send("noteon", {
                note: 57,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 57,
                velocity: m,
                channel: 7 - i,
              });
          }

          for (i = 0; i < 16; i++) {
            if (obj.itemGroups[5].items[i][0].isRun == 1) {
              m = 2;
            } else if (obj.itemGroups[5].items[i][0].i.c == "#000000") {
              m = 0;
            } else m = 1;

            if (i >= 8)
              output20.send("noteon", {
                note: 52,
                velocity: m,
                channel: 15 - i,
              });
            if (i < 8)
              output40.send("noteon", {
                note: 52,
                velocity: m,
                channel: 7 - i,
              });
          }
        //}
      }

      if (obj.responseSubType == 2) {
        //console.log(obj.itemGroups[0].items[5][0].executorBlocks[0].fader.v * 127)
        //fwing
        // sprobowac odczytac pozycje fadera
        //dupa = obj.itemGroups[0].items[5][0].executorBlocks[0].fader.v * 225;
        output40.send("cc", {
          controller: 52,
          value: obj.itemGroups[0].items[5][0].executorBlocks[0].fader.v * 127,
          channel: 0,
        });
        output40.send("cc", {
          controller: 53,
          value: obj.itemGroups[0].items[4][0].executorBlocks[0].fader.v * 127,
          channel: 0,
        });
        output40.send("cc", {
          controller: 54,
          value: obj.itemGroups[0].items[3][0].executorBlocks[0].fader.v * 127,
          channel: 0,
        });
        output40.send("cc", {
          controller: 55,
          value: obj.itemGroups[0].items[2][0].executorBlocks[0].fader.v * 127,
          channel: 0,
        });

        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[8 + 6][0].isRun,
          channel: 7,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[9 + 6][0].isRun,
          channel: 6,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[10 + 6][0].isRun,
          channel: 5,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[11 + 6][0].isRun,
          channel: 4,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[12 + 6][0].isRun,
          channel: 3,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[13 + 6][0].isRun,
          channel: 2,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[14 + 6][0].isRun,
          channel: 1,
        });
        output20.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[15 + 6][0].isRun,
          channel: 0,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[0 + 6][0].isRun,
          channel: 7,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[1 + 6][0].isRun,
          channel: 6,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[2 + 6][0].isRun,
          channel: 5,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[3 + 6][0].isRun,
          channel: 4,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[4 + 6][0].isRun,
          channel: 3,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[5 + 6][0].isRun,
          channel: 2,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[6 + 6][0].isRun,
          channel: 1,
        });
        output40.send("noteon", {
          note: 48,
          velocity: obj.itemGroups[0].items[7 + 6][0].isRun,
          channel: 0,
        });

        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[8][0].isRun,
          channel: 7,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[9][0].isRun,
          channel: 6,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[10][0].isRun,
          channel: 5,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[11][0].isRun,
          channel: 4,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[12][0].isRun,
          channel: 3,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[13][0].isRun,
          channel: 2,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[14][0].isRun,
          channel: 1,
        });
        output20.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[15][0].isRun,
          channel: 0,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[0][0].isRun,
          channel: 7,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[1][0].isRun,
          channel: 6,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[2][0].isRun,
          channel: 5,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[3][0].isRun,
          channel: 4,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[4][0].isRun,
          channel: 3,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[5][0].isRun,
          channel: 2,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[6][0].isRun,
          channel: 1,
        });
        output40.send("noteon", {
          note: 50,
          velocity: obj.itemGroups[1].items[7][0].isRun,
          channel: 0,
        });

        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[8][0].isRun,
          channel: 7,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[9][0].isRun,
          channel: 6,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[10][0].isRun,
          channel: 5,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[11][0].isRun,
          channel: 4,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[12][0].isRun,
          channel: 3,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[13][0].isRun,
          channel: 2,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[14][0].isRun,
          channel: 1,
        });
        output20.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[15][0].isRun,
          channel: 0,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[0][0].isRun,
          channel: 7,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[1][0].isRun,
          channel: 6,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[2][0].isRun,
          channel: 5,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[3][0].isRun,
          channel: 4,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[4][0].isRun,
          channel: 3,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[5][0].isRun,
          channel: 2,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[6][0].isRun,
          channel: 1,
        });
        output40.send("noteon", {
          note: 49,
          velocity: obj.itemGroups[2].items[7][0].isRun,
          channel: 0,
        });
      }
    }
  }
};

var tapTempo = require('tap-tempo')()

tapTempo.on('tempo', function(tempo){
  console.log('estimated tempo:', tempo)
})

/*
//ABLETON LINK--------------------
const abletonlink = require("abletonlink");
const link = new abletonlink();
phaseOld = 0;

//link.startUpdate(15, (beat, phase, bpm) => {

link.startUpdate(100, (beat, phase, bpm) => {
  //console.log("updated: ", beat, phase, bpm);
  if (Math.trunc(phase) != phaseOld) {
    phaseOld = Math.trunc(phase);
    //console.log("Phase: ", phaseOld," BPM: ", bpm);
    link.bpm = dupa;

    /*
client.send(
        '{"requestType":"playbacks_userInput","execIndex":' +
          exec.index[0][3] +
          ',"pageIndex":0' +
          ',"faderValue":' +
          (bpm / 225) +
          ',"type":1,"session":' +
          sessionnr +
          ',"maxRequests":0}'
      );*/
/*
    if (phaseOld == 0) {
      output40.send("noteon", {
        note: 87,
        velocity: 127,
        channel: 0,
      });
      output40.send("noteoff", {
        note: 90,
        velocity: 0,
        channel: 0,
      });
    }
    if (phaseOld == 1) {
      output40.send("noteon", {
        note: 88,
        velocity: 127,
        channel: 0,
      });
      output40.send("noteoff", {
        note: 87,
        velocity: 0,
        channel: 0,
      });
    }
    if (phaseOld == 2) {
      output40.send("noteon", {
        note: 89,
        velocity: 127,
        channel: 0,
      });
      output40.send("noteoff", {
        note: 88,
        velocity: 0,
        channel: 0,
      });
    }
    if (phaseOld == 3) {
      output40.send("noteon", {
        note: 90,
        velocity: 127,
        channel: 0,
      });
      output40.send("noteoff", {
        note: 89,
        velocity: 0,
        channel: 0,
      });
    }
  }
});*/
