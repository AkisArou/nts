// Every caller passes a separate allocation to a callback chosen at runtime.
// Once the per-callback contexts are full, the erased argument joins all callers.
// Keep callback and caller counts equal when enlarging the probe. For the
// control, let runN call cbN directly with the same allocation.

class Box {
    value: number;

    constructor(value: number) {
        this.value = value;
    }
}

let latest = new Box(0);
type Callback = (value: any) => number;

const cb0 = (box: Box): number => { latest = box; return latest.value + 0; };
const cb1 = (box: Box): number => { latest = box; return latest.value + 1; };
const cb2 = (box: Box): number => { latest = box; return latest.value + 2; };
const cb3 = (box: Box): number => { latest = box; return latest.value + 3; };
const cb4 = (box: Box): number => { latest = box; return latest.value + 4; };
const cb5 = (box: Box): number => { latest = box; return latest.value + 5; };
const cb6 = (box: Box): number => { latest = box; return latest.value + 6; };
const cb7 = (box: Box): number => { latest = box; return latest.value + 7; };
const cb8 = (box: Box): number => { latest = box; return latest.value + 8; };
const cb9 = (box: Box): number => { latest = box; return latest.value + 9; };
const cb10 = (box: Box): number => { latest = box; return latest.value + 10; };
const cb11 = (box: Box): number => { latest = box; return latest.value + 11; };
const cb12 = (box: Box): number => { latest = box; return latest.value + 12; };
const cb13 = (box: Box): number => { latest = box; return latest.value + 13; };
const cb14 = (box: Box): number => { latest = box; return latest.value + 14; };
const cb15 = (box: Box): number => { latest = box; return latest.value + 15; };
const cb16 = (box: Box): number => { latest = box; return latest.value + 16; };
const cb17 = (box: Box): number => { latest = box; return latest.value + 17; };
const cb18 = (box: Box): number => { latest = box; return latest.value + 18; };
const cb19 = (box: Box): number => { latest = box; return latest.value + 19; };
const cb20 = (box: Box): number => { latest = box; return latest.value + 20; };
const cb21 = (box: Box): number => { latest = box; return latest.value + 21; };
const cb22 = (box: Box): number => { latest = box; return latest.value + 22; };
const cb23 = (box: Box): number => { latest = box; return latest.value + 23; };
const cb24 = (box: Box): number => { latest = box; return latest.value + 24; };
const cb25 = (box: Box): number => { latest = box; return latest.value + 25; };
const cb26 = (box: Box): number => { latest = box; return latest.value + 26; };
const cb27 = (box: Box): number => { latest = box; return latest.value + 27; };
const cb28 = (box: Box): number => { latest = box; return latest.value + 28; };
const cb29 = (box: Box): number => { latest = box; return latest.value + 29; };
const cb30 = (box: Box): number => { latest = box; return latest.value + 30; };
const cb31 = (box: Box): number => { latest = box; return latest.value + 31; };
const cb32 = (box: Box): number => { latest = box; return latest.value + 32; };
const cb33 = (box: Box): number => { latest = box; return latest.value + 33; };
const cb34 = (box: Box): number => { latest = box; return latest.value + 34; };
const cb35 = (box: Box): number => { latest = box; return latest.value + 35; };
const cb36 = (box: Box): number => { latest = box; return latest.value + 36; };
const cb37 = (box: Box): number => { latest = box; return latest.value + 37; };
const cb38 = (box: Box): number => { latest = box; return latest.value + 38; };
const cb39 = (box: Box): number => { latest = box; return latest.value + 39; };
const cb40 = (box: Box): number => { latest = box; return latest.value + 40; };
const cb41 = (box: Box): number => { latest = box; return latest.value + 41; };
const cb42 = (box: Box): number => { latest = box; return latest.value + 42; };
const cb43 = (box: Box): number => { latest = box; return latest.value + 43; };
const cb44 = (box: Box): number => { latest = box; return latest.value + 44; };
const cb45 = (box: Box): number => { latest = box; return latest.value + 45; };
const cb46 = (box: Box): number => { latest = box; return latest.value + 46; };
const cb47 = (box: Box): number => { latest = box; return latest.value + 47; };
const cb48 = (box: Box): number => { latest = box; return latest.value + 48; };
const cb49 = (box: Box): number => { latest = box; return latest.value + 49; };
const cb50 = (box: Box): number => { latest = box; return latest.value + 50; };
const cb51 = (box: Box): number => { latest = box; return latest.value + 51; };
const cb52 = (box: Box): number => { latest = box; return latest.value + 52; };
const cb53 = (box: Box): number => { latest = box; return latest.value + 53; };
const cb54 = (box: Box): number => { latest = box; return latest.value + 54; };
const cb55 = (box: Box): number => { latest = box; return latest.value + 55; };
const cb56 = (box: Box): number => { latest = box; return latest.value + 56; };
const cb57 = (box: Box): number => { latest = box; return latest.value + 57; };
const cb58 = (box: Box): number => { latest = box; return latest.value + 58; };
const cb59 = (box: Box): number => { latest = box; return latest.value + 59; };
const cb60 = (box: Box): number => { latest = box; return latest.value + 60; };
const cb61 = (box: Box): number => { latest = box; return latest.value + 61; };
const cb62 = (box: Box): number => { latest = box; return latest.value + 62; };
const cb63 = (box: Box): number => { latest = box; return latest.value + 63; };
const cb64 = (box: Box): number => { latest = box; return latest.value + 64; };
const cb65 = (box: Box): number => { latest = box; return latest.value + 65; };
const cb66 = (box: Box): number => { latest = box; return latest.value + 66; };
const cb67 = (box: Box): number => { latest = box; return latest.value + 67; };
const cb68 = (box: Box): number => { latest = box; return latest.value + 68; };
const cb69 = (box: Box): number => { latest = box; return latest.value + 69; };
const cb70 = (box: Box): number => { latest = box; return latest.value + 70; };
const cb71 = (box: Box): number => { latest = box; return latest.value + 71; };
const cb72 = (box: Box): number => { latest = box; return latest.value + 72; };
const cb73 = (box: Box): number => { latest = box; return latest.value + 73; };
const cb74 = (box: Box): number => { latest = box; return latest.value + 74; };
const cb75 = (box: Box): number => { latest = box; return latest.value + 75; };
const cb76 = (box: Box): number => { latest = box; return latest.value + 76; };
const cb77 = (box: Box): number => { latest = box; return latest.value + 77; };
const cb78 = (box: Box): number => { latest = box; return latest.value + 78; };
const cb79 = (box: Box): number => { latest = box; return latest.value + 79; };
const cb80 = (box: Box): number => { latest = box; return latest.value + 80; };
const cb81 = (box: Box): number => { latest = box; return latest.value + 81; };
const cb82 = (box: Box): number => { latest = box; return latest.value + 82; };
const cb83 = (box: Box): number => { latest = box; return latest.value + 83; };
const cb84 = (box: Box): number => { latest = box; return latest.value + 84; };
const cb85 = (box: Box): number => { latest = box; return latest.value + 85; };
const cb86 = (box: Box): number => { latest = box; return latest.value + 86; };
const cb87 = (box: Box): number => { latest = box; return latest.value + 87; };
const cb88 = (box: Box): number => { latest = box; return latest.value + 88; };
const cb89 = (box: Box): number => { latest = box; return latest.value + 89; };
const cb90 = (box: Box): number => { latest = box; return latest.value + 90; };
const cb91 = (box: Box): number => { latest = box; return latest.value + 91; };
const cb92 = (box: Box): number => { latest = box; return latest.value + 92; };
const cb93 = (box: Box): number => { latest = box; return latest.value + 93; };
const cb94 = (box: Box): number => { latest = box; return latest.value + 94; };
const cb95 = (box: Box): number => { latest = box; return latest.value + 95; };
const cb96 = (box: Box): number => { latest = box; return latest.value + 96; };
const cb97 = (box: Box): number => { latest = box; return latest.value + 97; };
const cb98 = (box: Box): number => { latest = box; return latest.value + 98; };
const cb99 = (box: Box): number => { latest = box; return latest.value + 99; };
const cb100 = (box: Box): number => { latest = box; return latest.value + 100; };
const cb101 = (box: Box): number => { latest = box; return latest.value + 101; };
const cb102 = (box: Box): number => { latest = box; return latest.value + 102; };
const cb103 = (box: Box): number => { latest = box; return latest.value + 103; };
const cb104 = (box: Box): number => { latest = box; return latest.value + 104; };
const cb105 = (box: Box): number => { latest = box; return latest.value + 105; };
const cb106 = (box: Box): number => { latest = box; return latest.value + 106; };
const cb107 = (box: Box): number => { latest = box; return latest.value + 107; };
const cb108 = (box: Box): number => { latest = box; return latest.value + 108; };
const cb109 = (box: Box): number => { latest = box; return latest.value + 109; };
const cb110 = (box: Box): number => { latest = box; return latest.value + 110; };
const cb111 = (box: Box): number => { latest = box; return latest.value + 111; };
const cb112 = (box: Box): number => { latest = box; return latest.value + 112; };
const cb113 = (box: Box): number => { latest = box; return latest.value + 113; };
const cb114 = (box: Box): number => { latest = box; return latest.value + 114; };
const cb115 = (box: Box): number => { latest = box; return latest.value + 115; };
const cb116 = (box: Box): number => { latest = box; return latest.value + 116; };
const cb117 = (box: Box): number => { latest = box; return latest.value + 117; };
const cb118 = (box: Box): number => { latest = box; return latest.value + 118; };
const cb119 = (box: Box): number => { latest = box; return latest.value + 119; };
const cb120 = (box: Box): number => { latest = box; return latest.value + 120; };
const cb121 = (box: Box): number => { latest = box; return latest.value + 121; };
const cb122 = (box: Box): number => { latest = box; return latest.value + 122; };
const cb123 = (box: Box): number => { latest = box; return latest.value + 123; };
const cb124 = (box: Box): number => { latest = box; return latest.value + 124; };
const cb125 = (box: Box): number => { latest = box; return latest.value + 125; };
const cb126 = (box: Box): number => { latest = box; return latest.value + 126; };
const cb127 = (box: Box): number => { latest = box; return latest.value + 127; };
const cb128 = (box: Box): number => { latest = box; return latest.value + 128; };
const cb129 = (box: Box): number => { latest = box; return latest.value + 129; };
const cb130 = (box: Box): number => { latest = box; return latest.value + 130; };
const cb131 = (box: Box): number => { latest = box; return latest.value + 131; };
const cb132 = (box: Box): number => { latest = box; return latest.value + 132; };
const cb133 = (box: Box): number => { latest = box; return latest.value + 133; };
const cb134 = (box: Box): number => { latest = box; return latest.value + 134; };
const cb135 = (box: Box): number => { latest = box; return latest.value + 135; };
const cb136 = (box: Box): number => { latest = box; return latest.value + 136; };
const cb137 = (box: Box): number => { latest = box; return latest.value + 137; };
const cb138 = (box: Box): number => { latest = box; return latest.value + 138; };
const cb139 = (box: Box): number => { latest = box; return latest.value + 139; };
const cb140 = (box: Box): number => { latest = box; return latest.value + 140; };
const cb141 = (box: Box): number => { latest = box; return latest.value + 141; };
const cb142 = (box: Box): number => { latest = box; return latest.value + 142; };
const cb143 = (box: Box): number => { latest = box; return latest.value + 143; };
const cb144 = (box: Box): number => { latest = box; return latest.value + 144; };
const cb145 = (box: Box): number => { latest = box; return latest.value + 145; };
const cb146 = (box: Box): number => { latest = box; return latest.value + 146; };
const cb147 = (box: Box): number => { latest = box; return latest.value + 147; };
const cb148 = (box: Box): number => { latest = box; return latest.value + 148; };
const cb149 = (box: Box): number => { latest = box; return latest.value + 149; };
const cb150 = (box: Box): number => { latest = box; return latest.value + 150; };
const cb151 = (box: Box): number => { latest = box; return latest.value + 151; };
const cb152 = (box: Box): number => { latest = box; return latest.value + 152; };
const cb153 = (box: Box): number => { latest = box; return latest.value + 153; };
const cb154 = (box: Box): number => { latest = box; return latest.value + 154; };
const cb155 = (box: Box): number => { latest = box; return latest.value + 155; };
const cb156 = (box: Box): number => { latest = box; return latest.value + 156; };
const cb157 = (box: Box): number => { latest = box; return latest.value + 157; };
const cb158 = (box: Box): number => { latest = box; return latest.value + 158; };
const cb159 = (box: Box): number => { latest = box; return latest.value + 159; };
const cb160 = (box: Box): number => { latest = box; return latest.value + 160; };
const cb161 = (box: Box): number => { latest = box; return latest.value + 161; };
const cb162 = (box: Box): number => { latest = box; return latest.value + 162; };
const cb163 = (box: Box): number => { latest = box; return latest.value + 163; };
const cb164 = (box: Box): number => { latest = box; return latest.value + 164; };
const cb165 = (box: Box): number => { latest = box; return latest.value + 165; };
const cb166 = (box: Box): number => { latest = box; return latest.value + 166; };
const cb167 = (box: Box): number => { latest = box; return latest.value + 167; };
const cb168 = (box: Box): number => { latest = box; return latest.value + 168; };
const cb169 = (box: Box): number => { latest = box; return latest.value + 169; };
const cb170 = (box: Box): number => { latest = box; return latest.value + 170; };
const cb171 = (box: Box): number => { latest = box; return latest.value + 171; };
const cb172 = (box: Box): number => { latest = box; return latest.value + 172; };
const cb173 = (box: Box): number => { latest = box; return latest.value + 173; };
const cb174 = (box: Box): number => { latest = box; return latest.value + 174; };
const cb175 = (box: Box): number => { latest = box; return latest.value + 175; };
const cb176 = (box: Box): number => { latest = box; return latest.value + 176; };
const cb177 = (box: Box): number => { latest = box; return latest.value + 177; };
const cb178 = (box: Box): number => { latest = box; return latest.value + 178; };
const cb179 = (box: Box): number => { latest = box; return latest.value + 179; };
const cb180 = (box: Box): number => { latest = box; return latest.value + 180; };
const cb181 = (box: Box): number => { latest = box; return latest.value + 181; };
const cb182 = (box: Box): number => { latest = box; return latest.value + 182; };
const cb183 = (box: Box): number => { latest = box; return latest.value + 183; };
const cb184 = (box: Box): number => { latest = box; return latest.value + 184; };
const cb185 = (box: Box): number => { latest = box; return latest.value + 185; };
const cb186 = (box: Box): number => { latest = box; return latest.value + 186; };
const cb187 = (box: Box): number => { latest = box; return latest.value + 187; };
const cb188 = (box: Box): number => { latest = box; return latest.value + 188; };
const cb189 = (box: Box): number => { latest = box; return latest.value + 189; };
const cb190 = (box: Box): number => { latest = box; return latest.value + 190; };
const cb191 = (box: Box): number => { latest = box; return latest.value + 191; };
const cb192 = (box: Box): number => { latest = box; return latest.value + 192; };
const cb193 = (box: Box): number => { latest = box; return latest.value + 193; };
const cb194 = (box: Box): number => { latest = box; return latest.value + 194; };
const cb195 = (box: Box): number => { latest = box; return latest.value + 195; };
const cb196 = (box: Box): number => { latest = box; return latest.value + 196; };
const cb197 = (box: Box): number => { latest = box; return latest.value + 197; };
const cb198 = (box: Box): number => { latest = box; return latest.value + 198; };
const cb199 = (box: Box): number => { latest = box; return latest.value + 199; };
const cb200 = (box: Box): number => { latest = box; return latest.value + 200; };
const cb201 = (box: Box): number => { latest = box; return latest.value + 201; };
const cb202 = (box: Box): number => { latest = box; return latest.value + 202; };
const cb203 = (box: Box): number => { latest = box; return latest.value + 203; };
const cb204 = (box: Box): number => { latest = box; return latest.value + 204; };
const cb205 = (box: Box): number => { latest = box; return latest.value + 205; };
const cb206 = (box: Box): number => { latest = box; return latest.value + 206; };
const cb207 = (box: Box): number => { latest = box; return latest.value + 207; };
const cb208 = (box: Box): number => { latest = box; return latest.value + 208; };
const cb209 = (box: Box): number => { latest = box; return latest.value + 209; };
const cb210 = (box: Box): number => { latest = box; return latest.value + 210; };
const cb211 = (box: Box): number => { latest = box; return latest.value + 211; };
const cb212 = (box: Box): number => { latest = box; return latest.value + 212; };
const cb213 = (box: Box): number => { latest = box; return latest.value + 213; };
const cb214 = (box: Box): number => { latest = box; return latest.value + 214; };
const cb215 = (box: Box): number => { latest = box; return latest.value + 215; };
const cb216 = (box: Box): number => { latest = box; return latest.value + 216; };
const cb217 = (box: Box): number => { latest = box; return latest.value + 217; };
const cb218 = (box: Box): number => { latest = box; return latest.value + 218; };
const cb219 = (box: Box): number => { latest = box; return latest.value + 219; };
const cb220 = (box: Box): number => { latest = box; return latest.value + 220; };
const cb221 = (box: Box): number => { latest = box; return latest.value + 221; };
const cb222 = (box: Box): number => { latest = box; return latest.value + 222; };
const cb223 = (box: Box): number => { latest = box; return latest.value + 223; };
const cb224 = (box: Box): number => { latest = box; return latest.value + 224; };
const cb225 = (box: Box): number => { latest = box; return latest.value + 225; };
const cb226 = (box: Box): number => { latest = box; return latest.value + 226; };
const cb227 = (box: Box): number => { latest = box; return latest.value + 227; };
const cb228 = (box: Box): number => { latest = box; return latest.value + 228; };
const cb229 = (box: Box): number => { latest = box; return latest.value + 229; };
const cb230 = (box: Box): number => { latest = box; return latest.value + 230; };
const cb231 = (box: Box): number => { latest = box; return latest.value + 231; };
const cb232 = (box: Box): number => { latest = box; return latest.value + 232; };
const cb233 = (box: Box): number => { latest = box; return latest.value + 233; };
const cb234 = (box: Box): number => { latest = box; return latest.value + 234; };
const cb235 = (box: Box): number => { latest = box; return latest.value + 235; };
const cb236 = (box: Box): number => { latest = box; return latest.value + 236; };
const cb237 = (box: Box): number => { latest = box; return latest.value + 237; };
const cb238 = (box: Box): number => { latest = box; return latest.value + 238; };
const cb239 = (box: Box): number => { latest = box; return latest.value + 239; };
const cb240 = (box: Box): number => { latest = box; return latest.value + 240; };
const cb241 = (box: Box): number => { latest = box; return latest.value + 241; };
const cb242 = (box: Box): number => { latest = box; return latest.value + 242; };
const cb243 = (box: Box): number => { latest = box; return latest.value + 243; };
const cb244 = (box: Box): number => { latest = box; return latest.value + 244; };
const cb245 = (box: Box): number => { latest = box; return latest.value + 245; };
const cb246 = (box: Box): number => { latest = box; return latest.value + 246; };
const cb247 = (box: Box): number => { latest = box; return latest.value + 247; };
const cb248 = (box: Box): number => { latest = box; return latest.value + 248; };
const cb249 = (box: Box): number => { latest = box; return latest.value + 249; };
const cb250 = (box: Box): number => { latest = box; return latest.value + 250; };
const cb251 = (box: Box): number => { latest = box; return latest.value + 251; };
const cb252 = (box: Box): number => { latest = box; return latest.value + 252; };
const cb253 = (box: Box): number => { latest = box; return latest.value + 253; };
const cb254 = (box: Box): number => { latest = box; return latest.value + 254; };
const cb255 = (box: Box): number => { latest = box; return latest.value + 255; };
const cb256 = (box: Box): number => { latest = box; return latest.value + 256; };
const cb257 = (box: Box): number => { latest = box; return latest.value + 257; };
const cb258 = (box: Box): number => { latest = box; return latest.value + 258; };
const cb259 = (box: Box): number => { latest = box; return latest.value + 259; };
const cb260 = (box: Box): number => { latest = box; return latest.value + 260; };
const cb261 = (box: Box): number => { latest = box; return latest.value + 261; };
const cb262 = (box: Box): number => { latest = box; return latest.value + 262; };
const cb263 = (box: Box): number => { latest = box; return latest.value + 263; };
const cb264 = (box: Box): number => { latest = box; return latest.value + 264; };
const cb265 = (box: Box): number => { latest = box; return latest.value + 265; };
const cb266 = (box: Box): number => { latest = box; return latest.value + 266; };
const cb267 = (box: Box): number => { latest = box; return latest.value + 267; };
const cb268 = (box: Box): number => { latest = box; return latest.value + 268; };
const cb269 = (box: Box): number => { latest = box; return latest.value + 269; };
const cb270 = (box: Box): number => { latest = box; return latest.value + 270; };
const cb271 = (box: Box): number => { latest = box; return latest.value + 271; };
const cb272 = (box: Box): number => { latest = box; return latest.value + 272; };
const cb273 = (box: Box): number => { latest = box; return latest.value + 273; };
const cb274 = (box: Box): number => { latest = box; return latest.value + 274; };
const cb275 = (box: Box): number => { latest = box; return latest.value + 275; };
const cb276 = (box: Box): number => { latest = box; return latest.value + 276; };
const cb277 = (box: Box): number => { latest = box; return latest.value + 277; };
const cb278 = (box: Box): number => { latest = box; return latest.value + 278; };
const cb279 = (box: Box): number => { latest = box; return latest.value + 279; };
const cb280 = (box: Box): number => { latest = box; return latest.value + 280; };
const cb281 = (box: Box): number => { latest = box; return latest.value + 281; };
const cb282 = (box: Box): number => { latest = box; return latest.value + 282; };
const cb283 = (box: Box): number => { latest = box; return latest.value + 283; };
const cb284 = (box: Box): number => { latest = box; return latest.value + 284; };
const cb285 = (box: Box): number => { latest = box; return latest.value + 285; };
const cb286 = (box: Box): number => { latest = box; return latest.value + 286; };
const cb287 = (box: Box): number => { latest = box; return latest.value + 287; };
const cb288 = (box: Box): number => { latest = box; return latest.value + 288; };
const cb289 = (box: Box): number => { latest = box; return latest.value + 289; };
const cb290 = (box: Box): number => { latest = box; return latest.value + 290; };
const cb291 = (box: Box): number => { latest = box; return latest.value + 291; };
const cb292 = (box: Box): number => { latest = box; return latest.value + 292; };
const cb293 = (box: Box): number => { latest = box; return latest.value + 293; };
const cb294 = (box: Box): number => { latest = box; return latest.value + 294; };
const cb295 = (box: Box): number => { latest = box; return latest.value + 295; };
const cb296 = (box: Box): number => { latest = box; return latest.value + 296; };
const cb297 = (box: Box): number => { latest = box; return latest.value + 297; };
const cb298 = (box: Box): number => { latest = box; return latest.value + 298; };
const cb299 = (box: Box): number => { latest = box; return latest.value + 299; };
const cb300 = (box: Box): number => { latest = box; return latest.value + 300; };
const cb301 = (box: Box): number => { latest = box; return latest.value + 301; };
const cb302 = (box: Box): number => { latest = box; return latest.value + 302; };
const cb303 = (box: Box): number => { latest = box; return latest.value + 303; };
const cb304 = (box: Box): number => { latest = box; return latest.value + 304; };
const cb305 = (box: Box): number => { latest = box; return latest.value + 305; };
const cb306 = (box: Box): number => { latest = box; return latest.value + 306; };
const cb307 = (box: Box): number => { latest = box; return latest.value + 307; };
const cb308 = (box: Box): number => { latest = box; return latest.value + 308; };
const cb309 = (box: Box): number => { latest = box; return latest.value + 309; };
const cb310 = (box: Box): number => { latest = box; return latest.value + 310; };
const cb311 = (box: Box): number => { latest = box; return latest.value + 311; };
const cb312 = (box: Box): number => { latest = box; return latest.value + 312; };
const cb313 = (box: Box): number => { latest = box; return latest.value + 313; };
const cb314 = (box: Box): number => { latest = box; return latest.value + 314; };
const cb315 = (box: Box): number => { latest = box; return latest.value + 315; };
const cb316 = (box: Box): number => { latest = box; return latest.value + 316; };
const cb317 = (box: Box): number => { latest = box; return latest.value + 317; };
const cb318 = (box: Box): number => { latest = box; return latest.value + 318; };
const cb319 = (box: Box): number => { latest = box; return latest.value + 319; };
const cb320 = (box: Box): number => { latest = box; return latest.value + 320; };
const cb321 = (box: Box): number => { latest = box; return latest.value + 321; };
const cb322 = (box: Box): number => { latest = box; return latest.value + 322; };
const cb323 = (box: Box): number => { latest = box; return latest.value + 323; };
const cb324 = (box: Box): number => { latest = box; return latest.value + 324; };
const cb325 = (box: Box): number => { latest = box; return latest.value + 325; };
const cb326 = (box: Box): number => { latest = box; return latest.value + 326; };
const cb327 = (box: Box): number => { latest = box; return latest.value + 327; };
const cb328 = (box: Box): number => { latest = box; return latest.value + 328; };
const cb329 = (box: Box): number => { latest = box; return latest.value + 329; };
const cb330 = (box: Box): number => { latest = box; return latest.value + 330; };
const cb331 = (box: Box): number => { latest = box; return latest.value + 331; };
const cb332 = (box: Box): number => { latest = box; return latest.value + 332; };
const cb333 = (box: Box): number => { latest = box; return latest.value + 333; };
const cb334 = (box: Box): number => { latest = box; return latest.value + 334; };
const cb335 = (box: Box): number => { latest = box; return latest.value + 335; };
const cb336 = (box: Box): number => { latest = box; return latest.value + 336; };
const cb337 = (box: Box): number => { latest = box; return latest.value + 337; };
const cb338 = (box: Box): number => { latest = box; return latest.value + 338; };
const cb339 = (box: Box): number => { latest = box; return latest.value + 339; };
const cb340 = (box: Box): number => { latest = box; return latest.value + 340; };
const cb341 = (box: Box): number => { latest = box; return latest.value + 341; };
const cb342 = (box: Box): number => { latest = box; return latest.value + 342; };
const cb343 = (box: Box): number => { latest = box; return latest.value + 343; };
const cb344 = (box: Box): number => { latest = box; return latest.value + 344; };
const cb345 = (box: Box): number => { latest = box; return latest.value + 345; };
const cb346 = (box: Box): number => { latest = box; return latest.value + 346; };
const cb347 = (box: Box): number => { latest = box; return latest.value + 347; };
const cb348 = (box: Box): number => { latest = box; return latest.value + 348; };
const cb349 = (box: Box): number => { latest = box; return latest.value + 349; };
const cb350 = (box: Box): number => { latest = box; return latest.value + 350; };
const cb351 = (box: Box): number => { latest = box; return latest.value + 351; };
const cb352 = (box: Box): number => { latest = box; return latest.value + 352; };
const cb353 = (box: Box): number => { latest = box; return latest.value + 353; };
const cb354 = (box: Box): number => { latest = box; return latest.value + 354; };
const cb355 = (box: Box): number => { latest = box; return latest.value + 355; };
const cb356 = (box: Box): number => { latest = box; return latest.value + 356; };
const cb357 = (box: Box): number => { latest = box; return latest.value + 357; };
const cb358 = (box: Box): number => { latest = box; return latest.value + 358; };
const cb359 = (box: Box): number => { latest = box; return latest.value + 359; };
const cb360 = (box: Box): number => { latest = box; return latest.value + 360; };
const cb361 = (box: Box): number => { latest = box; return latest.value + 361; };
const cb362 = (box: Box): number => { latest = box; return latest.value + 362; };
const cb363 = (box: Box): number => { latest = box; return latest.value + 363; };
const cb364 = (box: Box): number => { latest = box; return latest.value + 364; };
const cb365 = (box: Box): number => { latest = box; return latest.value + 365; };
const cb366 = (box: Box): number => { latest = box; return latest.value + 366; };
const cb367 = (box: Box): number => { latest = box; return latest.value + 367; };
const cb368 = (box: Box): number => { latest = box; return latest.value + 368; };
const cb369 = (box: Box): number => { latest = box; return latest.value + 369; };
const cb370 = (box: Box): number => { latest = box; return latest.value + 370; };
const cb371 = (box: Box): number => { latest = box; return latest.value + 371; };
const cb372 = (box: Box): number => { latest = box; return latest.value + 372; };
const cb373 = (box: Box): number => { latest = box; return latest.value + 373; };
const cb374 = (box: Box): number => { latest = box; return latest.value + 374; };
const cb375 = (box: Box): number => { latest = box; return latest.value + 375; };
const cb376 = (box: Box): number => { latest = box; return latest.value + 376; };
const cb377 = (box: Box): number => { latest = box; return latest.value + 377; };
const cb378 = (box: Box): number => { latest = box; return latest.value + 378; };
const cb379 = (box: Box): number => { latest = box; return latest.value + 379; };
const cb380 = (box: Box): number => { latest = box; return latest.value + 380; };
const cb381 = (box: Box): number => { latest = box; return latest.value + 381; };
const cb382 = (box: Box): number => { latest = box; return latest.value + 382; };
const cb383 = (box: Box): number => { latest = box; return latest.value + 383; };
const cb384 = (box: Box): number => { latest = box; return latest.value + 384; };
const cb385 = (box: Box): number => { latest = box; return latest.value + 385; };
const cb386 = (box: Box): number => { latest = box; return latest.value + 386; };
const cb387 = (box: Box): number => { latest = box; return latest.value + 387; };
const cb388 = (box: Box): number => { latest = box; return latest.value + 388; };
const cb389 = (box: Box): number => { latest = box; return latest.value + 389; };
const cb390 = (box: Box): number => { latest = box; return latest.value + 390; };
const cb391 = (box: Box): number => { latest = box; return latest.value + 391; };
const cb392 = (box: Box): number => { latest = box; return latest.value + 392; };
const cb393 = (box: Box): number => { latest = box; return latest.value + 393; };
const cb394 = (box: Box): number => { latest = box; return latest.value + 394; };
const cb395 = (box: Box): number => { latest = box; return latest.value + 395; };
const cb396 = (box: Box): number => { latest = box; return latest.value + 396; };
const cb397 = (box: Box): number => { latest = box; return latest.value + 397; };
const cb398 = (box: Box): number => { latest = box; return latest.value + 398; };
const cb399 = (box: Box): number => { latest = box; return latest.value + 399; };
const cb400 = (box: Box): number => { latest = box; return latest.value + 400; };
const cb401 = (box: Box): number => { latest = box; return latest.value + 401; };
const cb402 = (box: Box): number => { latest = box; return latest.value + 402; };
const cb403 = (box: Box): number => { latest = box; return latest.value + 403; };
const cb404 = (box: Box): number => { latest = box; return latest.value + 404; };
const cb405 = (box: Box): number => { latest = box; return latest.value + 405; };
const cb406 = (box: Box): number => { latest = box; return latest.value + 406; };
const cb407 = (box: Box): number => { latest = box; return latest.value + 407; };
const cb408 = (box: Box): number => { latest = box; return latest.value + 408; };
const cb409 = (box: Box): number => { latest = box; return latest.value + 409; };
const cb410 = (box: Box): number => { latest = box; return latest.value + 410; };
const cb411 = (box: Box): number => { latest = box; return latest.value + 411; };
const cb412 = (box: Box): number => { latest = box; return latest.value + 412; };
const cb413 = (box: Box): number => { latest = box; return latest.value + 413; };
const cb414 = (box: Box): number => { latest = box; return latest.value + 414; };
const cb415 = (box: Box): number => { latest = box; return latest.value + 415; };
const cb416 = (box: Box): number => { latest = box; return latest.value + 416; };
const cb417 = (box: Box): number => { latest = box; return latest.value + 417; };
const cb418 = (box: Box): number => { latest = box; return latest.value + 418; };
const cb419 = (box: Box): number => { latest = box; return latest.value + 419; };
const cb420 = (box: Box): number => { latest = box; return latest.value + 420; };
const cb421 = (box: Box): number => { latest = box; return latest.value + 421; };
const cb422 = (box: Box): number => { latest = box; return latest.value + 422; };
const cb423 = (box: Box): number => { latest = box; return latest.value + 423; };
const cb424 = (box: Box): number => { latest = box; return latest.value + 424; };
const cb425 = (box: Box): number => { latest = box; return latest.value + 425; };
const cb426 = (box: Box): number => { latest = box; return latest.value + 426; };
const cb427 = (box: Box): number => { latest = box; return latest.value + 427; };
const cb428 = (box: Box): number => { latest = box; return latest.value + 428; };
const cb429 = (box: Box): number => { latest = box; return latest.value + 429; };
const cb430 = (box: Box): number => { latest = box; return latest.value + 430; };
const cb431 = (box: Box): number => { latest = box; return latest.value + 431; };
const cb432 = (box: Box): number => { latest = box; return latest.value + 432; };
const cb433 = (box: Box): number => { latest = box; return latest.value + 433; };
const cb434 = (box: Box): number => { latest = box; return latest.value + 434; };
const cb435 = (box: Box): number => { latest = box; return latest.value + 435; };
const cb436 = (box: Box): number => { latest = box; return latest.value + 436; };
const cb437 = (box: Box): number => { latest = box; return latest.value + 437; };
const cb438 = (box: Box): number => { latest = box; return latest.value + 438; };
const cb439 = (box: Box): number => { latest = box; return latest.value + 439; };
const cb440 = (box: Box): number => { latest = box; return latest.value + 440; };
const cb441 = (box: Box): number => { latest = box; return latest.value + 441; };
const cb442 = (box: Box): number => { latest = box; return latest.value + 442; };
const cb443 = (box: Box): number => { latest = box; return latest.value + 443; };
const cb444 = (box: Box): number => { latest = box; return latest.value + 444; };
const cb445 = (box: Box): number => { latest = box; return latest.value + 445; };
const cb446 = (box: Box): number => { latest = box; return latest.value + 446; };
const cb447 = (box: Box): number => { latest = box; return latest.value + 447; };
const cb448 = (box: Box): number => { latest = box; return latest.value + 448; };
const cb449 = (box: Box): number => { latest = box; return latest.value + 449; };
const cb450 = (box: Box): number => { latest = box; return latest.value + 450; };
const cb451 = (box: Box): number => { latest = box; return latest.value + 451; };
const cb452 = (box: Box): number => { latest = box; return latest.value + 452; };
const cb453 = (box: Box): number => { latest = box; return latest.value + 453; };
const cb454 = (box: Box): number => { latest = box; return latest.value + 454; };
const cb455 = (box: Box): number => { latest = box; return latest.value + 455; };
const cb456 = (box: Box): number => { latest = box; return latest.value + 456; };
const cb457 = (box: Box): number => { latest = box; return latest.value + 457; };
const cb458 = (box: Box): number => { latest = box; return latest.value + 458; };
const cb459 = (box: Box): number => { latest = box; return latest.value + 459; };
const cb460 = (box: Box): number => { latest = box; return latest.value + 460; };
const cb461 = (box: Box): number => { latest = box; return latest.value + 461; };
const cb462 = (box: Box): number => { latest = box; return latest.value + 462; };
const cb463 = (box: Box): number => { latest = box; return latest.value + 463; };
const cb464 = (box: Box): number => { latest = box; return latest.value + 464; };
const cb465 = (box: Box): number => { latest = box; return latest.value + 465; };
const cb466 = (box: Box): number => { latest = box; return latest.value + 466; };
const cb467 = (box: Box): number => { latest = box; return latest.value + 467; };
const cb468 = (box: Box): number => { latest = box; return latest.value + 468; };
const cb469 = (box: Box): number => { latest = box; return latest.value + 469; };
const cb470 = (box: Box): number => { latest = box; return latest.value + 470; };
const cb471 = (box: Box): number => { latest = box; return latest.value + 471; };
const cb472 = (box: Box): number => { latest = box; return latest.value + 472; };
const cb473 = (box: Box): number => { latest = box; return latest.value + 473; };
const cb474 = (box: Box): number => { latest = box; return latest.value + 474; };
const cb475 = (box: Box): number => { latest = box; return latest.value + 475; };
const cb476 = (box: Box): number => { latest = box; return latest.value + 476; };
const cb477 = (box: Box): number => { latest = box; return latest.value + 477; };
const cb478 = (box: Box): number => { latest = box; return latest.value + 478; };
const cb479 = (box: Box): number => { latest = box; return latest.value + 479; };
const cb480 = (box: Box): number => { latest = box; return latest.value + 480; };
const cb481 = (box: Box): number => { latest = box; return latest.value + 481; };
const cb482 = (box: Box): number => { latest = box; return latest.value + 482; };
const cb483 = (box: Box): number => { latest = box; return latest.value + 483; };
const cb484 = (box: Box): number => { latest = box; return latest.value + 484; };
const cb485 = (box: Box): number => { latest = box; return latest.value + 485; };
const cb486 = (box: Box): number => { latest = box; return latest.value + 486; };
const cb487 = (box: Box): number => { latest = box; return latest.value + 487; };
const cb488 = (box: Box): number => { latest = box; return latest.value + 488; };
const cb489 = (box: Box): number => { latest = box; return latest.value + 489; };
const cb490 = (box: Box): number => { latest = box; return latest.value + 490; };
const cb491 = (box: Box): number => { latest = box; return latest.value + 491; };
const cb492 = (box: Box): number => { latest = box; return latest.value + 492; };
const cb493 = (box: Box): number => { latest = box; return latest.value + 493; };
const cb494 = (box: Box): number => { latest = box; return latest.value + 494; };
const cb495 = (box: Box): number => { latest = box; return latest.value + 495; };
const cb496 = (box: Box): number => { latest = box; return latest.value + 496; };
const cb497 = (box: Box): number => { latest = box; return latest.value + 497; };
const cb498 = (box: Box): number => { latest = box; return latest.value + 498; };
const cb499 = (box: Box): number => { latest = box; return latest.value + 499; };
const cb500 = (box: Box): number => { latest = box; return latest.value + 500; };
const cb501 = (box: Box): number => { latest = box; return latest.value + 501; };
const cb502 = (box: Box): number => { latest = box; return latest.value + 502; };
const cb503 = (box: Box): number => { latest = box; return latest.value + 503; };
const cb504 = (box: Box): number => { latest = box; return latest.value + 504; };
const cb505 = (box: Box): number => { latest = box; return latest.value + 505; };
const cb506 = (box: Box): number => { latest = box; return latest.value + 506; };
const cb507 = (box: Box): number => { latest = box; return latest.value + 507; };
const cb508 = (box: Box): number => { latest = box; return latest.value + 508; };
const cb509 = (box: Box): number => { latest = box; return latest.value + 509; };
const cb510 = (box: Box): number => { latest = box; return latest.value + 510; };
const cb511 = (box: Box): number => { latest = box; return latest.value + 511; };

const callbacks: Callback[] = [
    cb0,
    cb1,
    cb2,
    cb3,
    cb4,
    cb5,
    cb6,
    cb7,
    cb8,
    cb9,
    cb10,
    cb11,
    cb12,
    cb13,
    cb14,
    cb15,
    cb16,
    cb17,
    cb18,
    cb19,
    cb20,
    cb21,
    cb22,
    cb23,
    cb24,
    cb25,
    cb26,
    cb27,
    cb28,
    cb29,
    cb30,
    cb31,
    cb32,
    cb33,
    cb34,
    cb35,
    cb36,
    cb37,
    cb38,
    cb39,
    cb40,
    cb41,
    cb42,
    cb43,
    cb44,
    cb45,
    cb46,
    cb47,
    cb48,
    cb49,
    cb50,
    cb51,
    cb52,
    cb53,
    cb54,
    cb55,
    cb56,
    cb57,
    cb58,
    cb59,
    cb60,
    cb61,
    cb62,
    cb63,
    cb64,
    cb65,
    cb66,
    cb67,
    cb68,
    cb69,
    cb70,
    cb71,
    cb72,
    cb73,
    cb74,
    cb75,
    cb76,
    cb77,
    cb78,
    cb79,
    cb80,
    cb81,
    cb82,
    cb83,
    cb84,
    cb85,
    cb86,
    cb87,
    cb88,
    cb89,
    cb90,
    cb91,
    cb92,
    cb93,
    cb94,
    cb95,
    cb96,
    cb97,
    cb98,
    cb99,
    cb100,
    cb101,
    cb102,
    cb103,
    cb104,
    cb105,
    cb106,
    cb107,
    cb108,
    cb109,
    cb110,
    cb111,
    cb112,
    cb113,
    cb114,
    cb115,
    cb116,
    cb117,
    cb118,
    cb119,
    cb120,
    cb121,
    cb122,
    cb123,
    cb124,
    cb125,
    cb126,
    cb127,
    cb128,
    cb129,
    cb130,
    cb131,
    cb132,
    cb133,
    cb134,
    cb135,
    cb136,
    cb137,
    cb138,
    cb139,
    cb140,
    cb141,
    cb142,
    cb143,
    cb144,
    cb145,
    cb146,
    cb147,
    cb148,
    cb149,
    cb150,
    cb151,
    cb152,
    cb153,
    cb154,
    cb155,
    cb156,
    cb157,
    cb158,
    cb159,
    cb160,
    cb161,
    cb162,
    cb163,
    cb164,
    cb165,
    cb166,
    cb167,
    cb168,
    cb169,
    cb170,
    cb171,
    cb172,
    cb173,
    cb174,
    cb175,
    cb176,
    cb177,
    cb178,
    cb179,
    cb180,
    cb181,
    cb182,
    cb183,
    cb184,
    cb185,
    cb186,
    cb187,
    cb188,
    cb189,
    cb190,
    cb191,
    cb192,
    cb193,
    cb194,
    cb195,
    cb196,
    cb197,
    cb198,
    cb199,
    cb200,
    cb201,
    cb202,
    cb203,
    cb204,
    cb205,
    cb206,
    cb207,
    cb208,
    cb209,
    cb210,
    cb211,
    cb212,
    cb213,
    cb214,
    cb215,
    cb216,
    cb217,
    cb218,
    cb219,
    cb220,
    cb221,
    cb222,
    cb223,
    cb224,
    cb225,
    cb226,
    cb227,
    cb228,
    cb229,
    cb230,
    cb231,
    cb232,
    cb233,
    cb234,
    cb235,
    cb236,
    cb237,
    cb238,
    cb239,
    cb240,
    cb241,
    cb242,
    cb243,
    cb244,
    cb245,
    cb246,
    cb247,
    cb248,
    cb249,
    cb250,
    cb251,
    cb252,
    cb253,
    cb254,
    cb255,
    cb256,
    cb257,
    cb258,
    cb259,
    cb260,
    cb261,
    cb262,
    cb263,
    cb264,
    cb265,
    cb266,
    cb267,
    cb268,
    cb269,
    cb270,
    cb271,
    cb272,
    cb273,
    cb274,
    cb275,
    cb276,
    cb277,
    cb278,
    cb279,
    cb280,
    cb281,
    cb282,
    cb283,
    cb284,
    cb285,
    cb286,
    cb287,
    cb288,
    cb289,
    cb290,
    cb291,
    cb292,
    cb293,
    cb294,
    cb295,
    cb296,
    cb297,
    cb298,
    cb299,
    cb300,
    cb301,
    cb302,
    cb303,
    cb304,
    cb305,
    cb306,
    cb307,
    cb308,
    cb309,
    cb310,
    cb311,
    cb312,
    cb313,
    cb314,
    cb315,
    cb316,
    cb317,
    cb318,
    cb319,
    cb320,
    cb321,
    cb322,
    cb323,
    cb324,
    cb325,
    cb326,
    cb327,
    cb328,
    cb329,
    cb330,
    cb331,
    cb332,
    cb333,
    cb334,
    cb335,
    cb336,
    cb337,
    cb338,
    cb339,
    cb340,
    cb341,
    cb342,
    cb343,
    cb344,
    cb345,
    cb346,
    cb347,
    cb348,
    cb349,
    cb350,
    cb351,
    cb352,
    cb353,
    cb354,
    cb355,
    cb356,
    cb357,
    cb358,
    cb359,
    cb360,
    cb361,
    cb362,
    cb363,
    cb364,
    cb365,
    cb366,
    cb367,
    cb368,
    cb369,
    cb370,
    cb371,
    cb372,
    cb373,
    cb374,
    cb375,
    cb376,
    cb377,
    cb378,
    cb379,
    cb380,
    cb381,
    cb382,
    cb383,
    cb384,
    cb385,
    cb386,
    cb387,
    cb388,
    cb389,
    cb390,
    cb391,
    cb392,
    cb393,
    cb394,
    cb395,
    cb396,
    cb397,
    cb398,
    cb399,
    cb400,
    cb401,
    cb402,
    cb403,
    cb404,
    cb405,
    cb406,
    cb407,
    cb408,
    cb409,
    cb410,
    cb411,
    cb412,
    cb413,
    cb414,
    cb415,
    cb416,
    cb417,
    cb418,
    cb419,
    cb420,
    cb421,
    cb422,
    cb423,
    cb424,
    cb425,
    cb426,
    cb427,
    cb428,
    cb429,
    cb430,
    cb431,
    cb432,
    cb433,
    cb434,
    cb435,
    cb436,
    cb437,
    cb438,
    cb439,
    cb440,
    cb441,
    cb442,
    cb443,
    cb444,
    cb445,
    cb446,
    cb447,
    cb448,
    cb449,
    cb450,
    cb451,
    cb452,
    cb453,
    cb454,
    cb455,
    cb456,
    cb457,
    cb458,
    cb459,
    cb460,
    cb461,
    cb462,
    cb463,
    cb464,
    cb465,
    cb466,
    cb467,
    cb468,
    cb469,
    cb470,
    cb471,
    cb472,
    cb473,
    cb474,
    cb475,
    cb476,
    cb477,
    cb478,
    cb479,
    cb480,
    cb481,
    cb482,
    cb483,
    cb484,
    cb485,
    cb486,
    cb487,
    cb488,
    cb489,
    cb490,
    cb491,
    cb492,
    cb493,
    cb494,
    cb495,
    cb496,
    cb497,
    cb498,
    cb499,
    cb500,
    cb501,
    cb502,
    cb503,
    cb504,
    cb505,
    cb506,
    cb507,
    cb508,
    cb509,
    cb510,
    cb511,
];

export function run0(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run1(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run2(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run3(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run4(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run5(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run6(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run7(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run8(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run9(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run10(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run11(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run12(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run13(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run14(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run15(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run16(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run17(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run18(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run19(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run20(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run21(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run22(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run23(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run24(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run25(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run26(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run27(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run28(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run29(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run30(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run31(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run32(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run33(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run34(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run35(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run36(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run37(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run38(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run39(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run40(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run41(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run42(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run43(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run44(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run45(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run46(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run47(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run48(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run49(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run50(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run51(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run52(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run53(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run54(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run55(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run56(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run57(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run58(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run59(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run60(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run61(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run62(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run63(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run64(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run65(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run66(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run67(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run68(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run69(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run70(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run71(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run72(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run73(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run74(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run75(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run76(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run77(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run78(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run79(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run80(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run81(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run82(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run83(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run84(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run85(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run86(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run87(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run88(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run89(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run90(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run91(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run92(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run93(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run94(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run95(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run96(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run97(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run98(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run99(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run100(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run101(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run102(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run103(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run104(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run105(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run106(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run107(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run108(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run109(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run110(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run111(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run112(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run113(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run114(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run115(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run116(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run117(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run118(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run119(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run120(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run121(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run122(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run123(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run124(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run125(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run126(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run127(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run128(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run129(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run130(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run131(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run132(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run133(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run134(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run135(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run136(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run137(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run138(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run139(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run140(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run141(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run142(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run143(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run144(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run145(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run146(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run147(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run148(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run149(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run150(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run151(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run152(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run153(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run154(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run155(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run156(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run157(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run158(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run159(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run160(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run161(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run162(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run163(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run164(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run165(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run166(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run167(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run168(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run169(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run170(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run171(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run172(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run173(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run174(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run175(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run176(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run177(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run178(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run179(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run180(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run181(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run182(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run183(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run184(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run185(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run186(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run187(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run188(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run189(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run190(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run191(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run192(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run193(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run194(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run195(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run196(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run197(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run198(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run199(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run200(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run201(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run202(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run203(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run204(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run205(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run206(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run207(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run208(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run209(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run210(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run211(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run212(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run213(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run214(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run215(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run216(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run217(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run218(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run219(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run220(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run221(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run222(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run223(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run224(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run225(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run226(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run227(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run228(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run229(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run230(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run231(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run232(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run233(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run234(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run235(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run236(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run237(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run238(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run239(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run240(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run241(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run242(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run243(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run244(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run245(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run246(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run247(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run248(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run249(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run250(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run251(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run252(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run253(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run254(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run255(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run256(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run257(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run258(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run259(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run260(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run261(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run262(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run263(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run264(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run265(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run266(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run267(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run268(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run269(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run270(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run271(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run272(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run273(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run274(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run275(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run276(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run277(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run278(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run279(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run280(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run281(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run282(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run283(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run284(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run285(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run286(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run287(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run288(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run289(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run290(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run291(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run292(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run293(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run294(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run295(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run296(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run297(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run298(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run299(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run300(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run301(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run302(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run303(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run304(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run305(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run306(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run307(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run308(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run309(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run310(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run311(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run312(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run313(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run314(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run315(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run316(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run317(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run318(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run319(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run320(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run321(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run322(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run323(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run324(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run325(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run326(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run327(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run328(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run329(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run330(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run331(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run332(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run333(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run334(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run335(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run336(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run337(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run338(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run339(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run340(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run341(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run342(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run343(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run344(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run345(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run346(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run347(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run348(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run349(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run350(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run351(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run352(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run353(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run354(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run355(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run356(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run357(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run358(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run359(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run360(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run361(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run362(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run363(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run364(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run365(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run366(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run367(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run368(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run369(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run370(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run371(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run372(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run373(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run374(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run375(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run376(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run377(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run378(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run379(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run380(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run381(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run382(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run383(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run384(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run385(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run386(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run387(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run388(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run389(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run390(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run391(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run392(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run393(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run394(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run395(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run396(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run397(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run398(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run399(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run400(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run401(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run402(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run403(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run404(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run405(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run406(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run407(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run408(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run409(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run410(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run411(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run412(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run413(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run414(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run415(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run416(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run417(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run418(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run419(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run420(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run421(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run422(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run423(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run424(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run425(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run426(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run427(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run428(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run429(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run430(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run431(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run432(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run433(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run434(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run435(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run436(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run437(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run438(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run439(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run440(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run441(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run442(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run443(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run444(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run445(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run446(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run447(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run448(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run449(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run450(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run451(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run452(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run453(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run454(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run455(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run456(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run457(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run458(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run459(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run460(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run461(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run462(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run463(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run464(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run465(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run466(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run467(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run468(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run469(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run470(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run471(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run472(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run473(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run474(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run475(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run476(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run477(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run478(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run479(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run480(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run481(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run482(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run483(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run484(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run485(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run486(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run487(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run488(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run489(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run490(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run491(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run492(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run493(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run494(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run495(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run496(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run497(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run498(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run499(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run500(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run501(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run502(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run503(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run504(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run505(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run506(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run507(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run508(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run509(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run510(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}

export function run511(value: number, pick: number): number {
    return callbacks[pick & 511](new Box(value));
}
