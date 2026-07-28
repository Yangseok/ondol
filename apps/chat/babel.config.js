module.exports = function (api) {
  api.cache(true);
  return {
    presets: [['babel-preset-expo', { jsxImportSource: 'nativewind' }], 'nativewind/babel'],
    // reanimated 4 의 워클릿 변환 — 반드시 마지막 플러그인이어야 한다.
    plugins: ['react-native-worklets/plugin'],
  };
};
