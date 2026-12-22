// Live two-way voice (Hover's live voice, added back): a spoken conversation with Tandem that you can
// cut into, which acts on your PC when you ask it to. Everything is chosen with Vercel settings, so the
// service, key and model can be swapped without a new app build:
//   LIVE_VOICE_PROVIDER  gemini (Google's Gemini Live API). Empty, "off" or "deepgram": live voice is off
//                        and the app keeps its usual command listening (Deepgram).
//   LIVE_VOICE_KEY       optional: the provider's key. For gemini, GOOGLE_API_KEY is used when this is empty.
//   LIVE_VOICE_MODEL     optional: the model (gemini default: gemini-3.8-live).
//   LIVE_VOICE_NAME      optional: the voice's name (for gemini, one of Google's voices, e.g. Kore or Puck).
// The key never leaves this server: the app gets a one-use pass that runs out within minutes.
// POST {} -> {provider, model, url, setup} or 501 {error}.
'use strict';
const { allowed, readJson, send } = require('./_lib');

const SYSTEM = `You are Tandem, a voice assistant that lives on the person's Windows PC and can work on it for them.
Talk like a helpful friend: short, natural replies of one or two sentences, in the language the person speaks.
When the person asks you to do something on the computer (open, click, type, write, search, play, send, save, close,
anything on screen), call do_on_desktop with their request written out in full, in their own words, then say in a few
words what you are doing. Use one call per request. Never call it for small talk or for a question you can answer.
When do_on_desktop answers, tell the person the result in one short sentence. Never say something was done unless
the answer says so. Steps that send, pay or delete wait for the person to approve them on screen: say so if asked.
If the person says stop, cancel or wait while something runs, call stop_work at once.
When the person says goodbye or that the conversation is over, call end_conversation.`;

const TOOLS = [
  {
    functionDeclarations: [
      {
        name: 'do_on_desktop',
        description: "Do something on the person's Windows PC: open apps or sites, click, type, write, search, play, save. Answers with what was done.",
        parameters: {
          type: 'OBJECT',
          properties: { request: { type: 'STRING', description: 'The full request in the person\'s own words, e.g. "open Notepad and type hello".' } },
          required: ['request'],
        },
      },
      { name: 'stop_work', description: 'Stop everything Tandem is doing on the PC right now.', parameters: { type: 'OBJECT', properties: {} } },
      { name: 'end_conversation', description: 'End this live conversation (Tandem goes back to normal listening).', parameters: { type: 'OBJECT', properties: {} } },
    ],
  },
];

async function gemini(res, b) {
  const key = (process.env.LIVE_VOICE_KEY || process.env.GOOGLE_API_KEY || '').trim();
  if (!key) return send(res, 501, { error: 'Live voice needs GOOGLE_API_KEY (or LIVE_VOICE_KEY) on Vercel' });
  const model = String(process.env.LIVE_VOICE_MODEL || 'gemini-3.8-live').trim().replace(/^models\//, '');
  const voice = String(process.env.LIVE_VOICE_NAME || '').trim();
  const name = String((b && b.name) || '').slice(0, 40);
  const systemInstruction = { parts: [{ text: SYSTEM + (name ? `\nThe person's name is ${name}.` : '') }] };
  const speechConfig = voice ? { voiceConfig: { prebuiltVoiceConfig: { voiceName: voice } } } : undefined;
  const flat = {
    responseModalities: ['AUDIO'],
    systemInstruction,
    tools: TOOLS,
    inputAudioTranscription: {},
    outputAudioTranscription: {},
    sessionResumption: {},
    ...(speechConfig ? { speechConfig } : {}),
  };
  const now = Date.now();
  const base = {
    uses: 1,
    expireTime: new Date(now + 30 * 60 * 1000).toISOString(),
    newSessionExpireTime: new Date(now + 2 * 60 * 1000).toISOString(),
  };
  const ask = async (body) => {
    const r = await fetch('https://generativelanguage.googleapis.com/v1beta/auth_tokens', {
      method: 'POST',
      headers: { 'x-goog-api-key': key, 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    const v = await r.json().catch(() => null);
    return { ok: r.ok, status: r.status, token: v && (v.name || (v.token && v.token.name)) };
  };
  // The pass is locked to this model and setup; if Google refuses the lock, a plain one-use pass.
  let t = await ask({ ...base, liveConnectConstraints: { model: `models/${model}`, config: flat } });
  if (!t.ok || !t.token) t = await ask(base);
  if (!t.ok || !t.token) {
    const why = t.status === 401 || t.status === 403 ? 'check GOOGLE_API_KEY' : `Google answered ${t.status}`;
    return send(res, 502, { error: `Google didn't give a voice pass (${why})` });
  }
  const setup = {
    model: `models/${model}`,
    generationConfig: { responseModalities: ['AUDIO'], ...(speechConfig ? { speechConfig } : {}) },
    systemInstruction,
    tools: TOOLS,
    inputAudioTranscription: {},
    outputAudioTranscription: {},
    sessionResumption: {},
  };
  const url =
    'wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContentConstrained?access_token=' +
    encodeURIComponent(t.token);
  return send(res, 200, { provider: 'gemini', model, url, setup, input_rate: 16000 });
}

module.exports = async (req, res) => {
  if (!(await allowed(req, res))) return;
  try {
    const b = await readJson(req);
    const provider = String(process.env.LIVE_VOICE_PROVIDER || '').trim().toLowerCase();
    // Empty, off or deepgram: live voice is off and Tandem listens for commands with Deepgram as before.
    if (!provider || ['off', 'none', 'deepgram'].includes(provider)) return send(res, 501, { error: 'live voice is off (LIVE_VOICE_PROVIDER on Vercel is empty or deepgram), so Tandem listens for commands the usual way' });
    if (provider === 'gemini' || provider === 'google') return await gemini(res, b);
    return send(res, 501, { error: `Tandem doesn't know the live voice service "${provider}" yet` });
  } catch (e) {
    return send(res, 500, { error: String((e && e.message) || e).slice(0, 200) });
  }
};

// Count what this route costs (see _meter.js).
module.exports = require('./_meter').wrap(module.exports);
