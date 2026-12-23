import "./globals.css";
import { PropsWithChildren } from "react";
import { Header } from "@/components/Header";
import Footer from "@/components/Footer";
import BetaBanner from "@/components/BetaBanner";
import { Providers } from "@/app/providers";
import { getAuth } from "@/state/user";
import { WebVitals } from "@/app/WebVitals";

export const dynamic = "force-dynamic";

export default function RootLayout({ children }: PropsWithChildren) {
  const user = getAuth();

  return (
    <html lang="en">
      <body
        className="flex flex-col h-screen m-0"
        style={{ fontFamily: "serif" }}
      >
        <WebVitals />
        <Providers user={user}>
          <BetaBanner />
          <Header />
          <div className="mb-auto p-2">{children}</div>
          <Footer />
        </Providers>
      </body>
    </html>
  );
}
