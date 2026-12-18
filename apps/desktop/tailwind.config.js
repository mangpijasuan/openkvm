/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        surface: {
          950: "#090B10",
          900: "#111520",
          800: "#1A2030",
        },
        accent: "#38BDF8",
      },
    },
  },
  plugins: [],
};
