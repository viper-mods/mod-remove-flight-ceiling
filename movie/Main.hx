// Aircraft Tools Live Scaleform Instrument Panel HUD (AS3, embedded DejaVu Sans Bold, 60 FPS).
//
// 100% GPU-safe Scaleform design matching VIper's proven Menu.hx / TachometerHud primitives:
//   - ONLY axis-aligned filled drawRect quads (ZERO drawRoundRect, ZERO lineStyle / hairlines)
//   - ZERO graphics.clear() or mesh re-tessellation after construction
//   - Smooth bars animate via scaleX / alpha / visible only; status pills toggle via .visible
//   - TextField color updates use .textColor (never setTextFormat in a loop)
//   - Resolution-aware anchoring via root.setLayout(uiW, uiH, posMode)
//     posMode: 0 = Bottom-Right, 1 = Top-Right, 2 = Bottom-Left
//
// Build: ./build.sh (needs Haxe 4 + python3); outputs aircraft_hud.gfx.

import flash.Lib;
import flash.display.Shape;
import flash.display.Sprite;
import flash.events.Event;
import flash.text.Font;
import flash.text.TextField;
import flash.text.TextFormat;
import flash.text.TextFormatAlign;

@:font("../../../../crates/viper/menu/DejaVuSans-Bold.ttf", " -~")
class HudFont extends Font {}

class AircraftHud extends Sprite {
	static inline var CARD_W = 376.0;
	static inline var CARD_H = 198.0;
	static inline var MARGIN_X = 48.0;
	static inline var MARGIN_Y = 48.0;

	static inline var MACH_X = 14.0;
	static inline var MACH_Y = 66.0;
	static inline var MACH_W = 348.0;
	static inline var MACH_H = 7.0;

	static inline var ENG_ROW_Y = 114.0;
	static inline var ENG_BAR_W = 62.0;
	static inline var ENG_BAR_H = 8.0;

	static inline var SURF_Y = 148.0;
	static inline var SURF_BAR_W = 84.0;
	static inline var SURF_BAR_H = 7.0;

	static inline var SMOOTH_K = 24.0;

	var font:String;
	var panel:Sprite;

	// Primary readouts
	var spdNum:TextField;
	var spdSub:TextField;
	var machText:TextField;
	var gText:TextField;
	var altText:TextField;
	var aglText:TextField;
	var vsText:TextField;

	// Mach bar layers
	var machBarBase:Shape;
	var machBarHot:Shape;

	// Per-engine cells (up to 4)
	var engCells:Array<Sprite>;
	var engLabels:Array<TextField>;
	var engVals:Array<TextField>;
	var engBarNorm:Array<Shape>;
	var engBarWet:Array<Shape>;
	var engBarRev:Array<Shape>;
	var engTarget:Array<Float>;
	var engDisplay:Array<Float>;
	var engState:Array<Int>; // 0=off, 1=norm, 2=wet, 3=rev

	// Airbrake & Flaps readouts + bars
	var brkVal:TextField;
	var flpVal:TextField;
	var brkBar:Shape;
	var flpBar:Shape;

	// Status badges (toggled via .visible only)
	var badgeAbBg:Shape;
	var badgeAbWetBg:Shape;
	var badgeAbText:TextField;

	var badgeRevBg:Shape;
	var badgeRevText:TextField;

	var badgeGlimBg:Shape;
	var badgeGlimText:TextField;

	var badgeWarnBg:Shape;
	var badgeWarnText:TextField;

	var badgeCeilText:TextField;

	var targetMachRatio:Float = 0.0;
	var displayMachRatio:Float = 0.0;
	var lastFrameMs:Int = 0;
	var flashTick:Int = 0;
	var warnActive:Bool = false;
	var overgActive:Bool = false;

	public function new() {
		super();
		Font.registerFont(HudFont);
		font = new HudFont().fontName;

		panel = new Sprite();
		panel.visible = false;
		addChild(panel);
		setLayout(1920.0, 1080.0, 0);

		// Static obsidian cockpit backdrop + crisp 1px borders + section dividers
		var bg = new Shape();
		fillRect(bg, 0, 0, CARD_W, CARD_H, 0x090D16, 0.86);
		// 1px frame
		fillRect(bg, 0, 0, CARD_W, 1, 0xFFFFFF, 0.18);
		fillRect(bg, 0, CARD_H - 1, CARD_W, 1, 0xFFFFFF, 0.18);
		fillRect(bg, 0, 1, 1, CARD_H - 2, 0xFFFFFF, 0.18);
		fillRect(bg, CARD_W - 1, 1, 1, CARD_H - 2, 0xFFFFFF, 0.18);
		// Cyan top aviation strip
		fillRect(bg, 1, 1, CARD_W - 2, 2, 0x22D3EE, 0.72);
		// Vertical separators in Row 1 (SPD | MACH | G)
		fillRect(bg, 152, 12, 1, 46, 0xFFFFFF, 0.14);
		fillRect(bg, 274, 12, 1, 46, 0xFFFFFF, 0.14);
		// Horizontal dividers
		fillRect(bg, 14, 79, CARD_W - 28, 1, 0xFFFFFF, 0.10);
		fillRect(bg, 14, 107, CARD_W - 28, 1, 0xFFFFFF, 0.10);
		fillRect(bg, 14, 141, CARD_W - 28, 1, 0xFFFFFF, 0.10);
		fillRect(bg, 14, 166, CARD_W - 28, 1, 0xFFFFFF, 0.10);

		// Mach track + M1.00 marker at 80% of track (scale 0..1.25 Mach)
		fillRect(bg, MACH_X, MACH_Y, MACH_W, MACH_H, 0xFFFFFF, 0.11);
		var m1x = MACH_X + MACH_W * 0.80;
		fillRect(bg, m1x, MACH_Y, MACH_W * 0.20, MACH_H, 0xF59E0B, 0.22);
		fillRect(bg, m1x, MACH_Y - 2, 1.5, MACH_H + 4, 0xF59E0B, 0.90);

		// Airbrake & Flaps tracks
		fillRect(bg, 56, SURF_Y + 4, SURF_BAR_W, SURF_BAR_H, 0xFFFFFF, 0.12);
		fillRect(bg, 232, SURF_Y + 4, SURF_BAR_W, SURF_BAR_H, 0xFFFFFF, 0.12);
		panel.addChild(bg);

		// Dynamic Mach bar layers
		machBarBase = makeBar(MACH_X, MACH_Y, MACH_W, MACH_H, 0x22D3EE, 0.94);
		machBarHot = makeBar(MACH_X, MACH_Y, MACH_W, MACH_H, 0xFF8A2B, 0.98);
		panel.addChild(machBarBase);
		panel.addChild(machBarHot);

		// Row 1 labels
		addLabel("IAS", 14, 8, 40, 11, 0x7E8CA6, TextFormatAlign.LEFT);
		addLabel("MACH", 162, 8, 60, 11, 0x7E8CA6, TextFormatAlign.LEFT);
		addLabel("G-LOAD", 284, 8, 78, 11, 0x7E8CA6, TextFormatAlign.LEFT);

		spdNum = makeText(30, 0xFFFFFF, TextFormatAlign.LEFT);
		spdNum.x = 14;
		spdNum.y = 20;
		spdNum.width = 92;
		spdNum.height = 36;
		spdNum.text = "0 KT";
		panel.addChild(spdNum);

		spdSub = makeText(12, 0x9AA4B2, TextFormatAlign.LEFT);
		spdSub.x = 102;
		spdSub.y = 35;
		spdSub.width = 48;
		spdSub.height = 18;
		spdSub.text = "0 m/s";
		panel.addChild(spdSub);

		machText = makeText(24, 0x22D3EE, TextFormatAlign.LEFT);
		machText.x = 162;
		machText.y = 24;
		machText.width = 108;
		machText.height = 32;
		machText.text = "M 0.00";
		panel.addChild(machText);

		gText = makeText(24, 0xE2E8F0, TextFormatAlign.LEFT);
		gText.x = 284;
		gText.y = 24;
		gText.width = 86;
		gText.height = 32;
		gText.text = "1.0G";
		panel.addChild(gText);

		// Row 2: ALT MSL | AGL | V/S
		altText = makeText(13, 0xF1F5F9, TextFormatAlign.LEFT);
		altText.x = 14;
		altText.y = 84;
		altText.width = 136;
		altText.height = 20;
		altText.text = "ALT 0m";
		panel.addChild(altText);

		aglText = makeText(13, 0x9AA4B2, TextFormatAlign.LEFT);
		aglText.x = 152;
		aglText.y = 84;
		aglText.width = 104;
		aglText.height = 20;
		aglText.text = "AGL 0m";
		panel.addChild(aglText);

		vsText = makeText(13, 0x34D399, TextFormatAlign.RIGHT);
		vsText.x = 256;
		vsText.y = 84;
		vsText.width = 106;
		vsText.height = 20;
		vsText.text = "V/S +0 m/s";
		panel.addChild(vsText);

		// Row 3: Per-engine live power bars (E1..E4)
		engCells = [];
		engLabels = [];
		engVals = [];
		engBarNorm = [];
		engBarWet = [];
		engBarRev = [];
		engTarget = [0.0, 0.0, 0.0, 0.0];
		engDisplay = [0.0, 0.0, 0.0, 0.0];
		engState = [0, 0, 0, 0];

		for (i in 0...4) {
			var cell = new Sprite();
			var cx = 14.0 + i * 88.0;
			cell.x = cx;
			cell.y = ENG_ROW_Y;

			var track = new Shape();
			fillRect(track, 0, 14, ENG_BAR_W, ENG_BAR_H, 0xFFFFFF, 0.12);
			cell.addChild(track);

			var bn = makeBar(0, 14, ENG_BAR_W, ENG_BAR_H, 0x34D399, 0.94);
			var bw = makeBar(0, 14, ENG_BAR_W, ENG_BAR_H, 0xFF6B2B, 0.98);
			var br = makeBar(0, 14, ENG_BAR_W, ENG_BAR_H, 0xF59E0B, 0.96);
			cell.addChild(bn);
			cell.addChild(bw);
			cell.addChild(br);

			var lbl = makeText(11, 0x9AA4B2, TextFormatAlign.LEFT);
			lbl.x = 0;
			lbl.y = -2;
			lbl.width = 24;
			lbl.height = 16;
			lbl.text = "E" + (i + 1);
			cell.addChild(lbl);

			var val = makeText(11, 0xF1F5F9, TextFormatAlign.RIGHT);
			val.x = 22;
			val.y = -2;
			val.width = 44;
			val.height = 16;
			val.text = "--";
			cell.addChild(val);

			cell.visible = (i == 0);
			panel.addChild(cell);

			engCells.push(cell);
			engLabels.push(lbl);
			engVals.push(val);
			engBarNorm.push(bn);
			engBarWet.push(bw);
			engBarRev.push(br);
		}

		// Row 4: Airbrake & Flaps bars + numeric %
		addLabel("BRK", 14, SURF_Y, 38, 12, 0x9AA4B2, TextFormatAlign.LEFT);
		brkBar = makeBar(56, SURF_Y + 4, SURF_BAR_W, SURF_BAR_H, 0xF59E0B, 0.95);
		panel.addChild(brkBar);

		brkVal = makeText(11, 0xCBD5E1, TextFormatAlign.LEFT);
		brkVal.x = 144;
		brkVal.y = SURF_Y;
		brkVal.width = 40;
		brkVal.height = 16;
		brkVal.text = "0%";
		panel.addChild(brkVal);

		addLabel("FLP", 190, SURF_Y, 38, 12, 0x9AA4B2, TextFormatAlign.LEFT);
		flpBar = makeBar(232, SURF_Y + 4, SURF_BAR_W, SURF_BAR_H, 0x38BDF8, 0.95);
		panel.addChild(flpBar);

		flpVal = makeText(11, 0xCBD5E1, TextFormatAlign.LEFT);
		flpVal.x = 320;
		flpVal.y = SURF_Y;
		flpVal.width = 44;
		flpVal.height = 16;
		flpVal.text = "0%";
		panel.addChild(flpVal);

		// Row 5: Status badges strip (y=172, height=19)
		badgeAbBg = makePill(14, 172, 64, 18, 0x334155);
		badgeAbWetBg = makePill(14, 172, 64, 18, 0xFF5A1F);
		panel.addChild(badgeAbBg);
		panel.addChild(badgeAbWetBg);
		badgeAbText = makePillText(14, 173, 64, 17, 0xF8FAFC);
		panel.addChild(badgeAbText);

		badgeRevBg = makePill(84, 172, 74, 18, 0xF59E0B);
		panel.addChild(badgeRevBg);
		badgeRevText = makePillText(84, 173, 74, 17, 0x0B0D12);
		panel.addChild(badgeRevText);

		badgeGlimBg = makePill(164, 172, 58, 18, 0x22D3EE);
		panel.addChild(badgeGlimBg);
		badgeGlimText = makePillText(164, 173, 58, 17, 0x06131C);
		panel.addChild(badgeGlimText);

		badgeWarnBg = makePill(228, 172, 74, 18, 0xEF4444);
		panel.addChild(badgeWarnBg);
		badgeWarnText = makePillText(228, 173, 74, 17, 0xFFFFFF);
		panel.addChild(badgeWarnText);

		badgeCeilText = makeText(10, 0x64748B, TextFormatAlign.RIGHT);
		badgeCeilText.x = 304;
		badgeCeilText.y = 174;
		badgeCeilText.width = 58;
		badgeCeilText.height = 16;
		badgeCeilText.text = "UNLIM";
		panel.addChild(badgeCeilText);

		lastFrameMs = Lib.getTimer();
		addEventListener(Event.ENTER_FRAME, onFrame);
	}

	static function fillRect(s:Shape, x:Float, y:Float, w:Float, h:Float, color:Int, alpha:Float) {
		s.graphics.beginFill(color, alpha);
		s.graphics.drawRect(x, y, w, h);
		s.graphics.endFill();
	}

	static inline function clamp01(v:Float):Float {
		return v < 0.0 ? 0.0 : (v > 1.0 ? 1.0 : v);
	}

	function makeBar(x:Float, y:Float, w:Float, h:Float, color:Int, alpha:Float):Shape {
		var s = new Shape();
		fillRect(s, 0, 0, w, h, color, alpha);
		s.x = x;
		s.y = y;
		s.scaleX = 0.0;
		s.visible = false;
		return s;
	}

	function makePill(x:Float, y:Float, w:Float, h:Float, color:Int):Shape {
		var s = new Shape();
		fillRect(s, x, y, w, h, color, 0.94);
		s.visible = false;
		return s;
	}

	function makeText(size:Int, color:Int, align:TextFormatAlign):TextField {
		var t = new TextField();
		t.embedFonts = true;
		t.selectable = false;
		t.defaultTextFormat = new TextFormat(font, size, color, null, null, null, null, null, align);
		return t;
	}

	function makePillText(x:Float, y:Float, w:Float, h:Float, color:Int):TextField {
		var t = makeText(11, color, TextFormatAlign.CENTER);
		t.x = x;
		t.y = y;
		t.width = w;
		t.height = h;
		t.visible = false;
		return t;
	}

	function addLabel(txt:String, x:Float, y:Float, w:Float, size:Int, color:Int, align:TextFormatAlign) {
		var t = makeText(size, color, align);
		t.x = x;
		t.y = y;
		t.width = w;
		t.height = size + 6;
		t.text = txt;
		panel.addChild(t);
	}

	function applyMachBar(ratio:Float) {
		var r = clamp01(ratio);
		if (r <= 0.005) {
			machBarBase.visible = false;
			machBarHot.visible = false;
			return;
		}
		machBarBase.visible = true;
		machBarBase.scaleX = r;
		var hot = r >= 0.72;
		machBarHot.visible = hot;
		if (hot) {
			machBarHot.scaleX = r;
			machBarHot.alpha = clamp01((r - 0.72) / 0.12);
		}
	}

	function applyEngBar(i:Int, val:Float, state:Int) {
		var r = clamp01(val);
		var show = r > 0.005 && state != 0;
		engBarNorm[i].visible = show && state == 1;
		engBarWet[i].visible = show && state == 2;
		engBarRev[i].visible = show && state == 3;
		if (show) {
			if (state == 1) engBarNorm[i].scaleX = r;
			else if (state == 2) engBarWet[i].scaleX = r;
			else if (state == 3) engBarRev[i].scaleX = r;
		}
	}

	function onFrame(_:Event) {
		var nowMs = Lib.getTimer();
		var dtMs = nowMs - lastFrameMs;
		lastFrameMs = nowMs;
		if (!panel.visible) return;

		var dt = dtMs / 1000.0;
		var alpha = (!Math.isFinite(dt) || dt <= 0.0 || dt >= 0.25) ? 1.0 : (1.0 - Math.exp(-dt * SMOOTH_K));

		displayMachRatio = clamp01(displayMachRatio + (targetMachRatio - displayMachRatio) * alpha);
		applyMachBar(displayMachRatio);

		for (i in 0...4) {
			if (engCells[i].visible) {
				engDisplay[i] = clamp01(engDisplay[i] + (engTarget[i] - engDisplay[i]) * alpha);
				applyEngBar(i, engDisplay[i], engState[i]);
			}
		}

		flashTick = (flashTick + 1) & 15;
		var flashHi = (flashTick < 8);
		if (warnActive) {
			badgeWarnBg.alpha = flashHi ? 1.0 : 0.42;
		}
		if (overgActive) {
			gText.textColor = flashHi ? 0xFF3B3B : 0xFCA5A5;
		}
	}

	@:keep public function setVisible(show:Bool):Bool {
		panel.visible = show;
		if (show) {
			lastFrameMs = Lib.getTimer();
		}
		return true;
	}

	@:keep public function setLayout(uiW:Float, uiH:Float, posMode:Int):Bool {
		if (!Math.isFinite(uiW) || !Math.isFinite(uiH) || uiW < 320.0 || uiH < 240.0) {
			uiW = 1920.0;
			uiH = 1080.0;
		}
		var scale = uiH / 1080.0;
		if (scale < 0.65) scale = 0.65;
		if (scale > 1.65) scale = 1.65;
		panel.scaleX = scale;
		panel.scaleY = scale;

		var w = CARD_W * scale;
		var h = CARD_H * scale;
		var mx = MARGIN_X * scale;
		var my = MARGIN_Y * scale;

		if (posMode == 1) {
			panel.x = uiW - w - mx;
			panel.y = my;
		} else if (posMode == 2) {
			panel.x = mx;
			panel.y = uiH - h - my;
		} else {
			panel.x = uiW - w - mx;
			panel.y = uiH - h - my;
		}
		return true;
	}

	@:keep public function setFlight(
		spdKts:Int,
		spdMs:Int,
		machX100:Int,
		gLoadText:String,
		gState:Int,
		altStr:String
	):Bool {
		if (spdKts < 0) spdKts = 0;
		if (spdMs < 0) spdMs = 0;
		spdNum.text = Std.string(spdKts) + " KT";
		spdSub.text = Std.string(spdMs) + " m/s";

		if (machX100 < 0) machX100 = 0;
		var machScaled = machX100 / 100.0;
		var mWhole = Std.int(machX100 / 100);
		var mFrac = machX100 % 100;
		machText.text = "M " + Std.string(mWhole) + "." + (mFrac < 10 ? "0" : "") + Std.string(mFrac);
		machText.textColor = (machScaled >= 0.90) ? 0xFF8A2B : 0x22D3EE;
		targetMachRatio = clamp01(machScaled / 1.25);

		gText.text = (gLoadText != null) ? gLoadText : "1.0G";
		overgActive = (gState == 2);
		if (gState == 0) gText.textColor = 0xE2E8F0;
		else if (gState == 1) gText.textColor = 0xF59E0B;
		else gText.textColor = 0xFF3B3B;

		altText.text = (altStr != null) ? altStr : "";
		return true;
	}

	@:keep public function setClimb(
		aglStr:String,
		vsStr:String,
		vsSign:Int,
		brkPct:Int,
		flpPct:Int,
		flags:Int
	):Bool {
		aglText.text = (aglStr != null) ? aglStr : "";
		vsText.text = (vsStr != null) ? vsStr : "";
		vsText.textColor = (vsSign > 0) ? 0x34D399 : ((vsSign < 0) ? 0xF59E0B : 0x9AA4B2);

		var bp = brkPct < 0 ? 0 : (brkPct > 100 ? 100 : brkPct);
		var fp = flpPct < 0 ? 0 : (flpPct > 100 ? 100 : flpPct);
		brkVal.text = Std.string(bp) + "%";
		brkVal.textColor = (bp > 2) ? 0xF59E0B : 0x9AA4B2;
		brkBar.visible = bp > 1;
		if (brkBar.visible) brkBar.scaleX = bp / 100.0;

		flpVal.text = Std.string(fp) + "%";
		flpVal.textColor = (fp > 2) ? 0x38BDF8 : 0x9AA4B2;
		flpBar.visible = fp > 1;
		if (flpBar.visible) flpBar.scaleX = fp / 100.0;

		var glimOn = (flags & 1) != 0;
		badgeGlimBg.visible = glimOn;
		badgeGlimText.visible = glimOn;
		if (glimOn) badgeGlimText.text = "GLIM";

		var engOff = (flags & 2) != 0;
		var rwrOn = (flags & 4) != 0;
		var tailOut = (flags & 8) != 0;
		warnActive = rwrOn || tailOut || engOff;
		badgeWarnBg.visible = warnActive;
		badgeWarnText.visible = warnActive;
		if (rwrOn) badgeWarnText.text = "RWR!";
		else if (tailOut) badgeWarnText.text = "TAIL OUT";
		else if (engOff) badgeWarnText.text = "ENG OFF";
		else badgeWarnBg.alpha = 1.0;

		badgeCeilText.text = ((flags & 16) != 0) ? "UNLIM" : "700m";
		return true;
	}

	function setOneEngine(i:Int, pct:Int, st:Int, vis:Bool) {
		engCells[i].visible = vis;
		if (!vis) return;
		if (pct < 0) pct = 0;
		if (pct > 150) pct = 150;
		engState[i] = st;
		engTarget[i] = clamp01(pct / 100.0);
		if (st == 0) {
			engVals[i].text = "OFF";
			engVals[i].textColor = 0xEF4444;
		} else if (st == 3) {
			engVals[i].text = "REV";
			engVals[i].textColor = 0xF59E0B;
		} else if (st == 2) {
			engVals[i].text = Std.string(pct) + "%";
			engVals[i].textColor = 0xFF8A2B;
		} else {
			engVals[i].text = Std.string(pct) + "%";
			engVals[i].textColor = 0xF1F5F9;
		}
	}

	// statesAndAbRev:
	//   bits 0..1: E1 state (0=off,1=norm,2=wet,3=rev)
	//   bits 2..3: E2 state
	//   bits 4..5: E3 state
	//   bits 6..7: E4 state
	//   bits 8..11: abMode (0=none,1=MIL,2=ARM,3=WET)
	//   bits 12..15: revMode (0=none,1=REV THR,2=TAXI REV)
	@:keep public function setEngines(
		e0:Int,
		e1:Int,
		e2:Int,
		e3:Int,
		statesAndAbRev:Int,
		count:Int
	):Bool {
		var n = count < 0 ? 0 : (count > 4 ? 4 : count);
		setOneEngine(0, e0, statesAndAbRev & 3, 0 < n);
		setOneEngine(1, e1, (statesAndAbRev >> 2) & 3, 1 < n);
		setOneEngine(2, e2, (statesAndAbRev >> 4) & 3, 2 < n);
		setOneEngine(3, e3, (statesAndAbRev >> 6) & 3, 3 < n);

		var abMode = (statesAndAbRev >> 8) & 15;
		var revMode = (statesAndAbRev >> 12) & 15;

		badgeAbBg.visible = (abMode == 1 || abMode == 2);
		badgeAbWetBg.visible = (abMode == 3);
		badgeAbText.visible = (abMode > 0);
		if (abMode == 1) {
			badgeAbText.text = "AB:MIL";
			badgeAbText.textColor = 0xCBD5E1;
		} else if (abMode == 2) {
			badgeAbText.text = "AB:ARM";
			badgeAbText.textColor = 0xFBBF24;
		} else if (abMode == 3) {
			badgeAbText.text = "AB:WET";
			badgeAbText.textColor = 0xFFFFFF;
		}

		badgeRevBg.visible = (revMode > 0);
		badgeRevText.visible = (revMode > 0);
		if (revMode == 1) badgeRevText.text = "REV THR";
		else if (revMode == 2) badgeRevText.text = "TAXI REV";
		return true;
	}
}

class Main {
	static function main() {
		var hud = new AircraftHud();
		var root:Dynamic = flash.Lib.current;
		root.addChild(hud);
		root.setFlight = hud.setFlight;
		root.setClimb = hud.setClimb;
		root.setEngines = hud.setEngines;
		root.setVisible = hud.setVisible;
		root.setLayout = hud.setLayout;
	}
}
