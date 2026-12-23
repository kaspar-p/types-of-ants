import React, { ReactNode } from "react";
import { Text } from "@/components/Text";

export function ErrorBoundary(props: {
  isError: boolean;
  fallback?: ReactNode;
  children: ReactNode;
}) {
  return props.isError
    ? (props.fallback ?? (
        <div>
          <Text>error...</Text>
        </div>
      ))
    : props.children;
}

export function LoadingBoundary(props: {
  isLoading: boolean;
  fallback?: ReactNode;
  children: ReactNode;
}) {
  if (props.isLoading)
    return (
      props.fallback ?? (
        <div>
          <Text>loading...</Text>
        </div>
      )
    );
  return props.children;
}

// export function errorOr<
//   const NullMap extends Record<string, T>,
//   const ReqMap extends { [x in keyof NullMap]: NonNullable<NullMap[x]> },
//   const T
// >(
//   loadingResults: boolean | boolean[],
//   errorResults: boolean | boolean[],
//   dataResults: NullMap,
//   callback: (props: ReqMap) => JSX.Element
// ): JSX.Element {
//   const loading = [loadingResults].flat().some((x) => x);
//   const error =
//     [errorResults].flat().some((x) => x) ||
//     !dataResults ||
//     Object.values(dataResults).some((x) => x === undefined);

//   if (loading) return <Loading />;
//   if (error) return <Error />;
//   console.log("dataresults: ", dataResults);
//   return callback(dataResults as unknown as ReqMap);
// }
